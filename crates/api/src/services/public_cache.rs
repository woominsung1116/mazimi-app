//! What is the same for everybody with the same filters, kept for a minute:
//! guests' catalogue answers (list, search, chip counts) and the rows a
//! member's list chooses from ([`super::candidates`]).
//!
//! Computing either reads the whole catalogue. An answer is kept at most [`MAX_AGE`] and never
//! past the next opening or closing or midnight in Korea; an admin correction
//! drops all of them ([`clear`]). One request per key computes, the others
//! wait for it. A member's answer never comes here: the callers decide that.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};

use axum::body::Bytes;
use chrono::{DateTime, Days, NaiveTime, TimeDelta, Utc};
use tokio::sync::OnceCell;

use super::recommendation_cache::{self, ResultCache, ResultKey, Weight};

const MAX_AGE: TimeDelta = TimeDelta::seconds(60);

impl Weight for Bytes {
    fn weight(&self) -> usize {
        self.len()
    }
}

/// Guests' answers: at most 300 or 24 MiB.
pub(crate) static ANSWERS: LazyLock<Kept<Bytes>> = LazyLock::new(|| Kept::new(300, 24 << 20));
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

/// The answers being computed now, by generation and request.
type Running<T> = HashMap<(u64, String), Arc<OnceCell<Arc<T>>>>;

/// Kept answers of one kind.
pub(crate) struct Kept<T> {
    answers: ResultCache<T>,
    running: Mutex<Running<T>>,
    max_entries: usize,
    max_bytes: usize,
}

/// Takes the entry out of [`Kept::running`] with its last user, however that one
/// ends (a client that hangs up drops the request).
struct Turn<'a, T> {
    running: &'a Mutex<Running<T>>,
    key: (u64, String),
    cell: Arc<OnceCell<Arc<T>>>,
}

impl<T> Drop for Turn<'_, T> {
    fn drop(&mut self) {
        let mut running = self.running.lock().expect("running answers lock");
        // The map's reference and this one.
        if Arc::strong_count(&self.cell) <= 2 {
            running.remove(&self.key);
        }
    }
}

impl<T: Weight> Kept<T> {
    pub(crate) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            answers: ResultCache::new(),
            running: Mutex::default(),
            max_entries,
            max_bytes,
        }
    }

    /// The kept answer to `request`, else the one `load` computes.
    pub(crate) async fn serve<E>(
        &self,
        request: String,
        load: impl Future<Output = Result<T, E>>,
    ) -> Result<Arc<T>, E> {
        if !recommendation_cache::keeps_answers() {
            return load.await.map(Arc::new);
        }
        let now = Utc::now();
        let generation = GENERATION.load(Relaxed);
        let key = ResultKey::new(&request, generation, mazimi_core::seoul_date(now));
        if let Some(hit) = self.answers.get(&key, &request, now) {
            return Ok(hit);
        }
        let turn = {
            let key = (generation, request.clone());
            let mut running = self.running.lock().expect("running answers lock");
            let cell = running.entry(key.clone()).or_default().clone();
            Turn {
                running: &self.running,
                key,
                cell,
            }
        };
        let answer = turn
            .cell
            .get_or_try_init(|| async {
                // Computed while this request was on its way here.
                let now = Utc::now();
                if let Some(hit) = self.answers.get(&key, &request, now) {
                    return Ok(hit);
                }
                // Asked before the answer is computed: without the snapshot
                // its rows are in another order, and it is not kept.
                let change = recommendation_cache::next_change(now);
                let answer = Arc::new(load.await?);
                if let Some(change) = change {
                    let until = (now + MAX_AGE).min(change).min(next_midnight(now));
                    self.answers.put_bounded(
                        key,
                        request.clone(),
                        until,
                        answer.clone(),
                        self.max_entries,
                        self.max_bytes,
                    );
                }
                Ok(answer)
            })
            .await?;
        Ok(answer.clone())
    }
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
