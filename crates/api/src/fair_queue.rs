//! Turns for work that would swamp the database: a few run at once, the
//! others wait, and clients take turns whatever each has waiting. Many people
//! can share one address (a mobile carrier), so within one client the
//! different texts asked for take turns too: a flood of one search holds back
//! itself, not the neighbours' searches.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::oneshot;

use crate::limits::Client;

/// Remembered texts per waiting client; more are forgotten together.
const TEXTS: usize = 1_000;

pub(crate) struct FairQueue {
    places: usize,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    running: usize,
    /// The clients with something waiting; the first has the next turn.
    line: VecDeque<Waiting>,
}

struct Waiting {
    client: Client,
    /// In order of arrival.
    asks: VecDeque<(String, oneshot::Sender<Turn>)>,
    /// How often each text had a turn while this client was in the line.
    served: HashMap<String, usize>,
}

impl Waiting {
    /// The first of the asks whose text had the fewest turns.
    fn next(&mut self) -> Option<oneshot::Sender<Turn>> {
        self.asks.retain(|(_, asker)| !asker.is_closed());
        let turns = |text: &String| self.served.get(text).copied().unwrap_or(0);
        let at = (0..self.asks.len()).min_by_key(|&at| turns(&self.asks[at].0))?;
        let (text, asker) = self.asks.remove(at)?;
        if self.served.len() >= TEXTS {
            self.served.clear();
        }
        *self.served.entry(text).or_default() += 1;
        Some(asker)
    }
}

/// A place in use; dropping it gives the next one their turn.
pub(crate) struct Turn(Option<Arc<FairQueue>>);

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(queue) = self.0.take() {
            let mut state = queue.state();
            state.running -= 1;
            queue.fill(&mut state);
        }
    }
}

impl FairQueue {
    pub(crate) fn new(places: usize) -> Arc<Self> {
        Arc::new(Self {
            places,
            state: Mutex::default(),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("fair queue lock")
    }

    /// A place for `client`, who asks for `text`, within `patience`. `None`
    /// when it takes longer or the client has `most` waiting already.
    pub(crate) async fn enter(
        self: &Arc<Self>,
        client: Client,
        text: &str,
        most: usize,
        patience: Duration,
    ) -> Option<Turn> {
        let turn = {
            let mut state = self.state();
            let (asker, turn) = oneshot::channel();
            let ask = (text.to_owned(), asker);
            match state.line.iter_mut().find(|w| w.client == client) {
                Some(waiting) => {
                    waiting.asks.retain(|(_, asker)| !asker.is_closed());
                    if waiting.asks.len() >= most {
                        return None;
                    }
                    waiting.asks.push_back(ask);
                }
                None => state.line.push_back(Waiting {
                    client,
                    asks: [ask].into(),
                    served: HashMap::new(),
                }),
            }
            self.fill(&mut state);
            turn
        };
        tokio::time::timeout(patience, turn).await.ok()?.ok()
    }

    /// Give every free place to whoever is next.
    fn fill(self: &Arc<Self>, state: &mut State) {
        while state.running < self.places {
            let Some(mut waiting) = state.line.pop_front() else {
                return;
            };
            while let Some(asker) = waiting.next() {
                match asker.send(Turn(Some(self.clone()))) {
                    Ok(()) => {
                        state.running += 1;
                        break;
                    }
                    // Gone in this moment. The lock is held: the turn must
                    // not give itself back.
                    Err(mut turn) => turn.0 = None,
                }
            }
            if !waiting.asks.is_empty() {
                state.line.push_back(waiting);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use uuid::Uuid;

    const LONG: Duration = Duration::from_secs(5);

    fn address(last: u8) -> Client {
        Client::Address(std::net::IpAddr::from([203, 0, 113, last]))
    }

    /// Ask, and note `name` in `order` when the turn comes; then pass it on.
    fn ask(
        queue: &Arc<FairQueue>,
        order: &Arc<Mutex<Vec<String>>>,
        client: Client,
        text: &str,
        name: &str,
    ) -> tokio::task::JoinHandle<()> {
        let (queue, order) = (queue.clone(), order.clone());
        let (text, name) = (text.to_owned(), name.to_owned());
        tokio::spawn(async move {
            let _turn = queue.enter(client, &text, 100, LONG).await.unwrap();
            order.lock().unwrap().push(name);
        })
    }

    #[tokio::test]
    async fn clients_take_turns_and_so_do_the_texts_of_one_address() {
        let queue = FairQueue::new(1);
        let order = Arc::default();
        let held = queue.enter(address(1), "월세", 100, LONG).await.unwrap();
        let mut asks = Vec::new();
        for n in 1..=5 {
            asks.push(ask(
                &queue,
                &order,
                address(1),
                "지원",
                &format!("flood{n}"),
            ));
            tokio::task::yield_now().await;
        }
        // Last to come: a neighbour behind the flooding address, a stranger
        // and a member.
        asks.push(ask(&queue, &order, address(1), "장학금", "neighbour"));
        tokio::task::yield_now().await;
        asks.push(ask(&queue, &order, address(2), "지원", "stranger"));
        tokio::task::yield_now().await;
        let member = Client::Member(Uuid::from_u128(1));
        asks.push(ask(&queue, &order, member, "지원", "member"));
        tokio::task::yield_now().await;
        drop(held);
        for ask in asks {
            ask.await.unwrap();
        }
        let order: Vec<String> = order.lock().unwrap().clone();
        assert_eq!(
            order,
            [
                "flood1",
                "stranger",
                "member",
                "neighbour",
                "flood2",
                "flood3",
                "flood4",
                "flood5"
            ]
        );
        let state = queue.state();
        assert!(state.running == 0 && state.line.is_empty(), "nothing kept");
    }

    #[tokio::test]
    async fn waiting_is_bounded_in_number_and_time_and_leaves_no_place_taken() {
        let queue = FairQueue::new(1);
        let short = Duration::from_millis(30);
        let held = queue.enter(address(1), "a", 2, LONG).await.unwrap();
        let enter = |text| queue.enter(address(1), text, 2, short);
        let (a, b, c) = tokio::join!(enter("b"), enter("c"), enter("d"));
        assert!(a.is_none() && b.is_none() && c.is_none());
        // The two that gave up no longer count, and are passed over.
        let (next, ()) = tokio::join!(queue.enter(address(1), "e", 2, LONG), async {
            tokio::time::sleep(short).await;
            drop(held);
        });
        assert!(next.is_some());
        assert_eq!(queue.state().running, 1);
        drop(next);
        assert_eq!(queue.state().running, 0);
    }

    /// Clients that come and go at every point never lose a place, and never
    /// more than the places run.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn places_survive_clients_that_hang_up() {
        let queue = FairQueue::new(3);
        let running = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = (0..600u64)
            .map(|n| {
                let (queue, running) = (queue.clone(), running.clone());
                tokio::spawn(async move {
                    let patience = Duration::from_micros(n * 37 % 9_000);
                    let text = (n % 5).to_string();
                    let turn = queue.enter(address((n % 7) as u8), &text, 50, patience);
                    if let Some(_turn) = turn.await {
                        assert!(running.fetch_add(1, SeqCst) < 3);
                        tokio::time::sleep(Duration::from_micros(n * 13 % 300)).await;
                        running.fetch_sub(1, SeqCst);
                    }
                })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        let mut held = Vec::new();
        for _ in 0..3 {
            held.push(queue.enter(address(1), "", 1, LONG).await.unwrap());
        }
        let state = queue.state();
        assert!(state.running == 3 && state.line.is_empty());
    }
}
