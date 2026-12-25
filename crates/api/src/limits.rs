//! Who a request counts against, how often one client may ask and how much
//! work it may have running.
//!
//! A signed-in member is counted by the user id of the verified token.
//! Everyone else is counted by address, and a mobile carrier puts many
//! people behind one address: its allowance is several times a member's. The
//! routes where guessing pays (sign-in, admin, publisher) keep strict buckets
//! per address ([`crate::client_ip::ClientNetworkKey`]).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::{
    body::{Body, HttpBody},
    extract::{Request, State},
    http::{header, Extensions, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use futures_util::{FutureExt, StreamExt};
use serde_json::json;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

use crate::client_ip::{address, network};
use crate::fair_queue::{FairQueue, Turn};
use crate::AppState;

/// Whom a request counts against. Set on every request by [`identify`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Client {
    Member(Uuid),
    Address(IpAddr),
}

/// The address of a request as a client, whoever is signed in. Set with it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Origin(pub Client);

/// `burst` requests at once, then one per `period`, for each client.
pub(crate) struct Bucket {
    burst: u32,
    period: Duration,
    /// When each client's allowance is whole again.
    whole: Mutex<HashMap<Client, Instant>>,
}

impl Bucket {
    fn new(burst: u32, period: Duration) -> Self {
        Self {
            burst,
            period,
            whole: Mutex::default(),
        }
    }

    /// Take one request at `now`, else how long until the next one is allowed.
    fn take_at(&self, client: Client, now: Instant) -> Result<(), Duration> {
        let mut whole = self.whole.lock().expect("allowances lock");
        let at = whole.entry(client).or_insert(now);
        let next = (*at).max(now) + self.period;
        let over = (next - now).saturating_sub(self.period * self.burst);
        if over > Duration::ZERO {
            return Err(over);
        }
        *at = next;
        Ok(())
    }

    /// Take one request from `client`'s allowance; the 429 when it is empty.
    #[allow(clippy::result_large_err)]
    pub(crate) fn take(&self, client: Client) -> Result<(), Response> {
        self.take_at(client, Instant::now()).map_err(|wait| {
            let after = HeaderValue::from(wait.as_secs() + 1);
            (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, after)],
                Json(json!({ "error": "Too many requests" })),
            )
                .into_response()
        })
    }

    fn forget_idle(&self) {
        let now = Instant::now();
        let mut whole = self.whole.lock().expect("allowances lock");
        whole.retain(|_, at| *at > now);
        whole.shrink_to_fit();
    }
}

/// The allowance of a member and of an address.
pub(crate) struct Allowance {
    member: Bucket,
    address: Bucket,
}

impl Allowance {
    fn of(&self, client: Client) -> &Bucket {
        match client {
            Client::Member(_) => &self.member,
            Client::Address(_) => &self.address,
        }
    }
}

/// Refuse a request over its client's allowance.
pub(crate) async fn allowance(
    State(allowance): State<Arc<Allowance>>,
    request: Request,
    next: Next,
) -> Response {
    let client = client_of(request.extensions());
    match allowance.of(client).take(client) {
        Ok(()) => next.run(request).await,
        Err(refused) => refused,
    }
}

fn client_of(extensions: &Extensions) -> Client {
    extensions
        .get()
        .copied()
        .unwrap_or(Client::Address(IpAddr::V4(Ipv4Addr::UNSPECIFIED)))
}

/// Work that may run at once, and how much of it one client may take: never
/// all of it, so one client cannot keep the others out.
pub(crate) struct Share {
    all: Arc<Semaphore>,
    member: usize,
    address: usize,
    clients: Mutex<HashMap<Client, Arc<Semaphore>>>,
}

/// A running piece of work. Fields drop in this order: the permits go back
/// before the client's entry is looked at.
pub(crate) struct Place {
    _all: OwnedSemaphorePermit,
    _own: OwnedSemaphorePermit,
    _entry: Entry,
}

/// Removes the client's entry once nobody uses it.
struct Entry {
    share: Arc<Share>,
    client: Client,
}

impl Drop for Entry {
    fn drop(&mut self) {
        let mut clients = self.share.clients.lock().expect("client shares lock");
        if clients
            .get(&self.client)
            .is_some_and(|own| Arc::strong_count(own) == 1)
        {
            clients.remove(&self.client);
        }
    }
}

impl Share {
    fn new(all: usize, member: usize, address: usize) -> Arc<Self> {
        Arc::new(Self {
            all: Arc::new(Semaphore::new(all)),
            member,
            address,
            clients: Mutex::default(),
        })
    }

    /// A place for `client` within `wait`, first in its own share and then in
    /// the whole.
    pub(crate) async fn enter(self: &Arc<Self>, client: Client, wait: Duration) -> Option<Place> {
        let entry = Entry {
            share: self.clone(),
            client,
        };
        let own = {
            let mut clients = self.clients.lock().expect("client shares lock");
            clients
                .entry(client)
                .or_insert_with(|| {
                    Arc::new(Semaphore::new(match client {
                        Client::Member(_) => self.member,
                        Client::Address(_) => self.address,
                    }))
                })
                .clone()
        };
        let places = async {
            let own = own.acquire_owned().await.ok()?;
            let all = self.all.clone().acquire_owned().await.ok()?;
            Some((all, own))
        };
        let (all, own) = tokio::time::timeout(wait, places).await.ok()??;
        Some(Place {
            _all: all,
            _own: own,
            _entry: entry,
        })
    }
}

/// How long a search waits for its turn before it is answered 503. A list
/// that comes late is worth more than one that is refused, and the app tries
/// again at once; it holds no database connection meanwhile.
const SEARCH_WAIT: Duration = Duration::from_secs(20);

/// Searches one client may have waiting. More from one address is a flood;
/// all of these take a few seconds.
const WAITING_PER_ADDRESS: usize = 60;
const WAITING_PER_MEMBER: usize = 10;

/// How long another request waits for a place before it is answered 503.
const TURN_WAIT: Duration = Duration::from_secs(10);

/// The longest a read may take. Nobody waits longer for a screen.
const READ_DEADLINE: Duration = Duration::from_secs(30);

/// Let a bounded number of requests work at once. The others wait here for a
/// turn, without a database connection, and then get a 503: a request that is
/// let in finds a connection in time for each of its queries. Searches wait
/// for a [`SearchShare`] instead; health checks are not under this.
pub(crate) async fn admit(
    State(limits): State<Arc<Limits>>,
    request: Request,
    next: Next,
) -> Response {
    let client = client_of(request.extensions());
    // A write waits for its body before it takes a place, or whoever sends
    // none would keep everybody out. An admin's PDF is larger than what is
    // read here; its route reads it, after the sign-in is checked.
    let path = request.uri().path();
    let pdf = path.starts_with("/api/v1/admin/") && path.ends_with("/form-pdf");
    let (request, _held) = if request.method().is_safe() || pdf {
        (request, None)
    } else {
        let (parts, body) = request.into_parts();
        // By address, whoever is signed in: several accounts are one sender.
        let origin = parts.extensions.get().map_or(client, |Origin(o)| *o);
        let receipt = Receipt {
            receiving: limits.receiving.clone(),
            origin,
            bytes: 0,
            open: false,
        };
        match tokio::time::timeout(BODY_DEADLINE, read_body(receipt, body)).await {
            Ok(Ok((body, held))) => (Request::from_parts(parts, body.into()), Some(held)),
            Ok(Err(refused)) => return refused,
            Err(_) => return refusal(StatusCode::REQUEST_TIMEOUT, "Request body too slow"),
        }
    };
    let Some(_place) = limits.work.enter(client, TURN_WAIT).await else {
        return crate::errors::busy("too many requests in work").into_response();
    };
    next.run(request).await
}

/// How long a body may stand still. A phone that changes networks is back
/// sooner, or its connection is lost.
const BODY_STANDSTILL: Duration = Duration::from_secs(20);

/// How long a whole body may take: the largest one at 8 KiB/s (64 kbit/s).
const BODY_DEADLINE: Duration =
    Duration::from_secs(crate::DEFAULT_BODY_LIMIT_BYTES as u64 / (8 * 1024));

/// The part of a body that counts against no budget. The app's own bodies are
/// smaller, and pass while somebody floods the API with others.
const FREE_BODY: usize = 4 * 1024;

/// Memory for the rest of all bodies, and for those of one address: at least
/// two of the largest.
const BODY_BYTES: usize = 32 << 20;
const BODY_BYTES_PER_ADDRESS: usize = 4 << 20;

/// Bodies that are not there yet, of all and of one address. Each keeps a
/// connection open. One that came with its request is not counted.
const OPEN_BODIES: usize = 2048;
const OPEN_BODIES_PER_ADDRESS: usize = 64;

/// What the bodies of all requests hold now.
#[derive(Default)]
struct Receiving(Mutex<HashMap<Option<Client>, Held>>);

/// Of one address, or of all (`None`).
#[derive(Default, Clone, Copy, PartialEq)]
struct Held {
    bytes: usize,
    open: usize,
}

/// The share of one request's body in [`Receiving`], given back with it.
struct Receipt {
    receiving: Arc<Receiving>,
    origin: Client,
    bytes: usize,
    open: bool,
}

impl Receipt {
    /// Hold `bytes` and, if `open`, a connection: `false` when that is more
    /// than all or this address may have. Giving back always works.
    fn hold(&mut self, bytes: usize, open: bool) -> bool {
        let mut held = self.receiving.0.lock().expect("bodies lock");
        let after = |now: Held| Held {
            bytes: now.bytes - self.bytes + bytes,
            open: now.open - usize::from(self.open) + usize::from(open),
        };
        let all = after(held.get(&None).copied().unwrap_or_default());
        let own = after(held.get(&Some(self.origin)).copied().unwrap_or_default());
        let more_bytes =
            bytes > self.bytes && (all.bytes > BODY_BYTES || own.bytes > BODY_BYTES_PER_ADDRESS);
        let more_open =
            open && !self.open && (all.open > OPEN_BODIES || own.open > OPEN_BODIES_PER_ADDRESS);
        if more_bytes || more_open {
            return false;
        }
        for (who, now) in [(None, all), (Some(self.origin), own)] {
            if now == Held::default() {
                held.remove(&who);
            } else {
                held.insert(who, now);
            }
        }
        (self.bytes, self.open) = (bytes, open);
        true
    }
}

impl Drop for Receipt {
    fn drop(&mut self) {
        self.hold(0, false);
    }
}

/// An answer before the body is read. The connection ends with it, and what
/// the client still sends is not kept.
fn refusal(status: StatusCode, error: &str) -> Response {
    let close = [(header::CONNECTION, "close")];
    (status, close, Json(json!({ "error": error }))).into_response()
}

fn no_room() -> Response {
    let close = [(header::CONNECTION, "close")];
    (close, crate::errors::busy("too many bodies on their way")).into_response()
}

/// The whole body and what it holds. The route checks its own, smaller limit
/// again.
async fn read_body(mut receipt: Receipt, body: Body) -> Result<(Vec<u8>, Receipt), Response> {
    let too_large = || refusal(StatusCode::PAYLOAD_TOO_LARGE, "Request body too large");
    if body.size_hint().lower() > crate::DEFAULT_BODY_LIMIT_BYTES as u64 {
        return Err(too_large());
    }
    let mut read = Vec::new();
    let mut chunks = body.into_data_stream();
    loop {
        let next = match chunks.next().now_or_never() {
            Some(next) => next,
            None => {
                if !receipt.hold(receipt.bytes, true) {
                    return Err(no_room());
                }
                tokio::time::timeout(BODY_STANDSTILL, chunks.next())
                    .await
                    .map_err(|_| refusal(StatusCode::REQUEST_TIMEOUT, "Request body stood still"))?
            }
        };
        let Some(chunk) = next else {
            receipt.hold(receipt.bytes, false);
            return Ok((read, receipt));
        };
        let chunk = chunk.map_err(|_| refusal(StatusCode::BAD_REQUEST, "Invalid request body"))?;
        let size = read.len() + chunk.len();
        if size > crate::DEFAULT_BODY_LIMIT_BYTES {
            return Err(too_large());
        }
        if size > read.capacity() {
            // Counted by the memory it takes, not by what is in it.
            let room = size
                .max(2 * read.capacity())
                .min(crate::DEFAULT_BODY_LIMIT_BYTES);
            if !receipt.hold(room.saturating_sub(FREE_BODY), receipt.open) {
                return Err(no_room());
            }
            read.reserve_exact(room - read.len());
        }
        read.extend_from_slice(&chunk);
    }
}

/// End a read that takes too long.
pub(crate) async fn deadline(request: Request, next: Next) -> Response {
    // Writes are never cut off half way. The assistant, the admin reports and
    // sign-in with another provider have their own, longer limits.
    let path = request.uri().path();
    let bounded = request.method().is_safe()
        && !path.contains("/assistant")
        && !path.starts_with("/api/v1/admin/")
        && !path.starts_with("/api/v1/auth/");
    if !bounded {
        return next.run(request).await;
    }
    match tokio::time::timeout(READ_DEADLINE, next.run(request)).await {
        Ok(response) => response,
        Err(_) => crate::errors::busy("a read took too long").into_response(),
    }
}

/// The searches that read the whole catalogue: at most half of the database
/// connections. More at once only slow each other down on the database's few
/// cores, and the many short requests need the rest.
#[derive(Clone)]
pub(crate) struct SearchShare(Arc<FairQueue>);

impl SearchShare {
    /// A turn for `client`, who searches for `text` (empty for a list).
    pub(crate) async fn enter(
        &self,
        client: Client,
        text: Option<&str>,
    ) -> Result<Turn, (StatusCode, Json<serde_json::Value>)> {
        let text = text.unwrap_or_default().trim().to_lowercase();
        let most = match client {
            Client::Member(_) => WAITING_PER_MEMBER,
            Client::Address(_) => WAITING_PER_ADDRESS,
        };
        let asked = Instant::now();
        let turn = self.0.enter(client, &text, most, SEARCH_WAIT).await;
        tracing::debug!(
            waited_ms = asked.elapsed().as_millis() as u64,
            "search turn"
        );
        turn.ok_or_else(|| crate::errors::busy("no turn for another search"))
    }
}

impl axum::extract::FromRef<AppState> for SearchShare {
    fn from_ref(state: &AppState) -> Self {
        state.limits.searches.clone()
    }
}

/// Every limit of one app.
pub(crate) struct Limits {
    /// Reading and writing in the app. One member may do 100 a minute after
    /// 100 at once; an address 600 a minute after 600.
    pub general: Arc<Allowance>,
    /// Routes that compute a whole list from what the body says: the same for
    /// a member, half of the above for an address.
    pub costly: Arc<Allowance>,
    /// Refresh and logout: 5, then one per 12 s. A valid refresh token counts
    /// against its user, anything else against the address, so guessing is as
    /// slow as ever and people who share an address do not lock each other
    /// out.
    pub session: Bucket,
    /// All requests in work: one client gets a part of it.
    work: Arc<Share>,
    receiving: Arc<Receiving>,
    searches: SearchShare,
}

impl Limits {
    pub(crate) fn new(connections: u32) -> Arc<Self> {
        let member = || Bucket::new(100, Duration::from_millis(600));
        // A request holds a connection for a part of its time only. More than
        // this at once would wait for one past the pool's three seconds.
        let work = (connections as usize * 8).max(64);
        let searches = (connections as usize / 2).max(2);
        Arc::new(Self {
            general: Arc::new(Allowance {
                member: member(),
                address: Bucket::new(600, Duration::from_millis(100)),
            }),
            costly: Arc::new(Allowance {
                member: member(),
                address: Bucket::new(300, Duration::from_millis(200)),
            }),
            session: Bucket::new(5, Duration::from_secs(12)),
            work: Share::new(work, work / 4, work / 2),
            receiving: Arc::default(),
            searches: SearchShare(FairQueue::new(searches)),
        })
    }

    /// Drop the buckets of clients that are gone, every five minutes for as
    /// long as the app exists.
    pub(crate) fn spawn_cleanup(self: &Arc<Self>) {
        let limits = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(300)).await;
                let Some(limits) = limits.upgrade() else {
                    return;
                };
                for allowance in [&limits.general, &limits.costly] {
                    allowance.member.forget_idle();
                    allowance.address.forget_idle();
                }
                limits.session.forget_idle();
            }
        });
    }
}

/// Names the client of a request.
pub(crate) async fn identify(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let origin = Client::Address(network(address(request.headers(), request.extensions())));
    let client = crate::auth::bearer_user(request.headers(), &state.jwt_secret)
        .map_or(origin, Client::Member);
    request.extensions_mut().insert(Origin(origin));
    request.extensions_mut().insert(client);
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever comes, what the bodies hold stays within its bounds, one
    /// address leaves room for the others, and everything is given back.
    #[test]
    fn bodies_on_their_way_are_bounded_in_all_and_by_address() {
        let receiving = Arc::<Receiving>::default();
        let receipt = |n: u8| Receipt {
            receiving: receiving.clone(),
            origin: Client::Address(IpAddr::V4(Ipv4Addr::new(10, 0, 0, n))),
            bytes: 0,
            open: false,
        };
        let mib = 1 << 20;
        let mut held: Vec<Receipt> = Vec::new();
        for n in 0..10 {
            for k in 0..5 {
                let mut one = receipt(n);
                let fits = k < 4 && n < 8;
                assert_eq!(one.hold(mib, false), fits, "{n} {k}");
                held.push(one);
            }
        }
        assert!(!receipt(9).hold(1, false), "all is used");
        assert!(receipt(9).hold(0, true), "a small one still comes");
        held.clear();
        assert!(receiving.0.lock().unwrap().is_empty());
        for n in 0..33 {
            for k in 0..65 {
                let mut one = receipt(n);
                assert_eq!(one.hold(0, true), k < 64 && n < 32, "{n} {k}");
                held.push(one);
            }
        }
        // One that is complete leaves its place and keeps its memory.
        assert!(held[0].hold(mib, true) && held[0].hold(mib, false));
        assert!(receipt(0).hold(0, true));
        held.clear();
        assert!(receiving.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_bucket_holds_its_burst_and_refills_one_per_period() {
        let bucket = Bucket::new(3, Duration::from_secs(10));
        let guest = Client::Address("203.0.113.7".parse().unwrap());
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        for _ in 0..3 {
            assert_eq!(bucket.take_at(guest, at(0)), Ok(()));
        }
        assert_eq!(bucket.take_at(guest, at(4)), Err(Duration::from_secs(6)));
        let member = Client::Member(Uuid::from_u128(1));
        assert_eq!(bucket.take_at(member, at(4)), Ok(()));
        assert_eq!(bucket.take_at(guest, at(10)), Ok(()));
        assert!(bucket.take_at(guest, at(10)).is_err());
        for _ in 0..3 {
            assert_eq!(bucket.take_at(guest, at(100)), Ok(()));
        }
        assert!(bucket.take_at(guest, at(100)).is_err());
    }

    #[tokio::test]
    async fn one_client_never_fills_the_whole_share() {
        let share = Share::new(6, 2, 3);
        let wait = Duration::from_millis(20);
        let guest = Client::Address("203.0.113.7".parse().unwrap());
        let member = Client::Member(Uuid::from_u128(1));
        let mut held = Vec::new();
        for _ in 0..3 {
            held.push(share.enter(guest, wait).await.unwrap());
        }
        assert!(share.enter(guest, wait).await.is_none(), "its own cap");
        for _ in 0..2 {
            held.push(share.enter(member, wait).await.unwrap());
        }
        assert!(share.enter(member, wait).await.is_none(), "its own cap");
        let other = Client::Member(Uuid::from_u128(2));
        held.push(share.enter(other, wait).await.unwrap());
        assert!(share.enter(other, wait).await.is_none(), "all taken");

        drop(held);
        assert!(share.clients.lock().unwrap().is_empty(), "nothing is kept");
        assert!(share.enter(guest, wait).await.is_some());
    }
}
