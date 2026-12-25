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

/// Takes the entry out of [`Kept::running`]: with its first user once the
/// answer is there, which is then kept or not to be reused, else with its last
/// one, however that one ends (a client that hangs up drops the request).
struct Turn<'a, T> {
    running: &'a Mutex<Running<T>>,
    key: (u64, String),
    cell: Arc<OnceCell<Arc<T>>>,
}

impl<T> Drop for Turn<'_, T> {
    fn drop(&mut self) {
        let mut running = self.running.lock().expect("running answers lock");
        // Given back while the lock is held: two that end together would
        // otherwise each count the other.
        let own = std::mem::take(&mut self.cell);
        let done = own.initialized();
        let same = |cell: &mut Arc<_>| Arc::ptr_eq(cell, &own);
        if running.get_mut(&self.key).is_some_and(same) && (done || Arc::strong_count(&own) == 2) {
            running.remove(&self.key);
        }
        drop(own);
        drop(running);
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

    fn turn(&self, key: (u64, String)) -> Turn<'_, T> {
        let mut running = self.running.lock().expect("running answers lock");
        let cell = running.entry(key.clone()).or_default().clone();
        Turn {
            running: &self.running,
            key,
            cell,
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
        let turn = self.turn((generation, request.clone()));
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

    /// A finished answer left here would be served without an end.
    #[test]
    fn a_finished_answer_is_out_of_the_running_ones_with_its_first_user() {
        let kept: Kept<Bytes> = Kept::new(1, 1);
        let turn = || kept.turn((0, "list".into()));
        let running = || kept.running.lock().unwrap().len();
        let (first, second) = (turn(), turn());
        first.cell.set(Arc::default()).unwrap();
        drop(first);
        assert_eq!(running(), 0);
        // The next one computes anew, and the late user leaves it alone.
        let next = turn();
        assert!(next.cell.get().is_none());
        drop(second);
        assert_eq!(running(), 1);
        // Nobody computed it: the others go on, the last one clears up.
        let other = turn();
        drop(next);
        assert_eq!(running(), 1);
        drop(other);
        assert_eq!(running(), 0);
    }

    #[test]
    fn users_who_give_up_together_leave_nothing_behind() {
        let kept: Kept<Bytes> = Kept::new(1, 1);
        for round in 0..20_000 {
            let start = std::sync::Barrier::new(2);
            let turns = [0, 1].map(|_| kept.turn((round, String::new())));
            std::thread::scope(|scope| {
                for turn in turns {
                    let start = &start;
                    scope.spawn(move || {
                        start.wait();
                        drop(turn);
                    });
                }
            });
        }
        assert_eq!(kept.running.lock().unwrap().len(), 0);
    }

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
