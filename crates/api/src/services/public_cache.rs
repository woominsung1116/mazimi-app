//! Guests' catalogue answers (list, search, chip counts), kept for a minute.
//!
//! Every guest with the same filters gets the same bytes, and computing them
//! reads the whole catalogue. An answer is kept at most [`MAX_AGE`] and never
//! past the next opening or closing or midnight in Korea; an admin correction
//! drops all of them ([`clear`]). One request per key computes, the others
//! wait for it. Signed-in answers never come here: the callers decide that.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};

use axum::body::Bytes;
use chrono::{DateTime, Days, NaiveTime, TimeDelta, Utc};
use tokio::sync::OnceCell;

use super::recommendation_cache::{self, ResultCache, ResultKey, Weight};

const MAX_AGE: TimeDelta = TimeDelta::seconds(60);
const MAX_ENTRIES: usize = 300;
const MAX_BYTES: usize = 24 << 20;

impl Weight for Bytes {
    fn weight(&self) -> usize {
        self.len()
    }
}

static ANSWERS: LazyLock<ResultCache<Bytes>> = LazyLock::new(ResultCache::new);
/// The answers being computed now, by generation and request.
type Running = HashMap<(u64, String), Arc<OnceCell<Arc<Bytes>>>>;
static RUNNING: LazyLock<Mutex<Running>> = LazyLock::new(Mutex::default);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Forget every answer, also those being computed now.
pub(crate) fn clear() {
    GENERATION.fetch_add(1, Relaxed);
}

/// Midnight in Korea after `now`.
fn next_midnight(now: DateTime<Utc>) -> DateTime<Utc> {
    let tomorrow = mazimi_core::seoul_date(now) + Days::new(1);
    tomorrow.and_time(NaiveTime::MIN).and_utc() - TimeDelta::hours(9)
}

/// Takes the entry out of [`RUNNING`] with its last user, however that one
/// ends (a client that hangs up drops the request).
struct Turn {
    key: (u64, String),
    cell: Arc<OnceCell<Arc<Bytes>>>,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().expect("running answers lock");
        // The map's reference and this one.
        if Arc::strong_count(&self.cell) <= 2 {
            running.remove(&self.key);
        }
    }
}

/// The kept answer to `request`, else the one `load` computes.
pub(crate) async fn serve<E>(
    request: String,
    load: impl Future<Output = Result<Bytes, E>>,
) -> Result<Bytes, E> {
    if !recommendation_cache::keeps_answers() {
        return load.await;
    }
    let now = Utc::now();
    let generation = GENERATION.load(Relaxed);
    let key = ResultKey::new(&request, generation, mazimi_core::seoul_date(now));
    if let Some(hit) = ANSWERS.get(&key, &request, now) {
        return Ok((*hit).clone());
    }
    let turn = {
        let key = (generation, request.clone());
        let mut running = RUNNING.lock().expect("running answers lock");
        let cell = running.entry(key.clone()).or_default().clone();
        Turn { key, cell }
    };
    let answer = turn
        .cell
        .get_or_try_init(|| async {
            // Computed while this request was on its way here.
            let now = Utc::now();
            if let Some(hit) = ANSWERS.get(&key, &request, now) {
                return Ok(hit);
            }
            // Asked before the answer is computed: without the snapshot its
            // rows are in another order, and it is not kept.
            let change = recommendation_cache::next_change(now);
            let answer = Arc::new(load.await?);
            if let Some(change) = change {
                let until = (now + MAX_AGE).min(change).min(next_midnight(now));
                ANSWERS.put_bounded(
                    key,
                    request.clone(),
                    until,
                    answer.clone(),
                    MAX_ENTRIES,
                    MAX_BYTES,
                );
            }
            Ok(answer)
        })
        .await?;
    Ok((**answer).clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midnight_is_korean() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            next_midnight(at("2026-12-31T14:59:59Z")),
            at("2026-12-31T15:00:00Z")
        );
        assert_eq!(
            next_midnight(at("2026-12-31T15:00:00Z")),
            at("2027-01-01T15:00:00Z")
        );
    }
}
