//! The rows a member's list to browse chooses from, kept for a minute.
//!
//! Finding and ordering them reads the whole catalogue, and is the same for
//! everybody with the same filters: a [`Candidate`] holds only what a guest
//! would get too, under a key of filter values ([`super::public_cache`]
//! bounds its age). What depends on the person (the rows their answers hide,
//! their places, their own copies) and the final order are decided here in
//! every request ([`arrange`]), and the caller reads the rows of the page
//! afresh.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use mazimi_core::models::Place;
use mazimi_core::youth_fit::{self, GateProfile, Verdict};
use uuid::Uuid;

use super::public_cache::Kept;
use super::recommendation_cache::Weight;
use super::standing::Mix;

/// At most 32 filters or 16 MiB.
pub(crate) static CANDIDATES: LazyLock<Kept<Vec<Candidate>>> =
    LazyLock::new(|| Kept::new(32, 16 << 20));

/// One row that passes the filters.
#[derive(Debug, Clone)]
pub(crate) struct Candidate {
    pub id: Uuid,
    /// What it is one copy of, if there are others.
    pub programme: Option<Uuid>,
    /// The stored verdict; `None` for a row that has none yet.
    pub verdict: Option<Verdict>,
    /// The source leaves its region open.
    pub unresolved: bool,
    /// 0 open, 1 not begun, 2 over.
    pub open_state: i32,
    /// It leaves its area to check.
    pub area_open: bool,
    /// For some regions only.
    pub regional: bool,
    /// Rank of the week it closes in, the announced rows after the others; the
    /// same for all in other orders.
    pub week: i64,
    /// Rank in the chosen order.
    pub rank: i64,
}

impl sqlx::FromRow<'_, sqlx::postgres::PgRow> for Candidate {
    fn from_row(row: &sqlx::postgres::PgRow) -> sqlx::Result<Self> {
        use sqlx::Row;
        Ok(Self {
            id: row.try_get("id")?,
            programme: row.try_get("programme")?,
            verdict: row
                .try_get::<Option<&str>, _>("verdict")?
                .and_then(Verdict::parse),
            unresolved: row.try_get("unresolved")?,
            open_state: row.try_get("open_state")?,
            area_open: row.try_get("area_open")?,
            regional: row.try_get("regional")?,
            week: row.try_get("week")?,
            rank: row.try_get("rank")?,
        })
    }
}

impl Weight for Vec<Candidate> {
    fn weight(&self) -> usize {
        self.len() * std::mem::size_of::<Candidate>()
    }
}

/// What the order needs to know of the member and the request.
pub(crate) struct Viewer<'a> {
    /// Without [`Place::General`].
    pub places: HashMap<Uuid, Place>,
    /// The rows the list keeps whatever their stored verdict says.
    pub kept: HashSet<Uuid>,
    /// How the rows for nearly everybody are mixed in.
    pub mix: Option<&'a Mix>,
    /// For rows the places do not have yet.
    pub gate: GateProfile,
    /// The rows they saved, track, prepare or have an alert on.
    pub own: HashSet<Uuid>,
    /// The list is limited to a region.
    pub by_region: bool,
}

/// The rows the member's list shows, in its order. Of one programme's copies
/// one is listed: never a closed one while another is not; the member's own;
/// else an open one, one they do not fail, one that states its area, without
/// a region the nationwide one; else the first in the order.
pub(crate) fn arrange(rows: &[Candidate], viewer: &Viewer) -> Vec<Uuid> {
    let mut shown = Vec::with_capacity(rows.len());
    for row in rows {
        let place = viewer.places.get(&row.id).copied().unwrap_or_default();
        let verdict = row.verdict.filter(|_| !viewer.kept.contains(&row.id));
        if place.hidden() || verdict.is_some_and(|v| youth_fit::demoted(v, viewer.gate)) {
            continue;
        }
        let late = match place {
            Place::Fails => 3,
            Place::AnotherWay => 2,
            Place::Open => 1,
            _ if verdict.is_some_and(|v| youth_fit::flag_tier(v, viewer.gate)) => 1,
            _ => 0,
        };
        let (fits, meets) = match place {
            Place::MeetsSeveral => (true, 0),
            Place::Meets => (true, 1),
            Place::ForMost | Place::MeetsBroadly => (false, 2),
            _ => (false, 3),
        };
        let order = (
            late,
            // A region left open is one more thing to check.
            viewer.by_region && row.unresolved,
            !fits,
            row.week,
            meets,
            row.rank,
        );
        shown.push((order, row));
    }
    shown.sort_unstable_by_key(|(order, _)| *order);
    // The rows for nearly everybody, numbered among themselves, take their
    // places (odd) between the others (even); none of those is moved past
    // another, and what is left to check stays after all of them.
    let present: HashSet<Uuid> = shown.iter().map(|(_, row)| row.id).collect();
    let mixed: HashMap<Uuid, i64> = viewer
        .mix
        .iter()
        .flat_map(|mix| {
            let ids = mix.rows.iter().filter(|id| present.contains(id));
            ids.zip(0..)
                .map(|(id, n)| (*id, 2 * (mix.first + n * mix.every) + 1))
        })
        .collect();
    let mut others = 0;
    let mut placed: Vec<_> = shown
        .into_iter()
        .map(|((late, ..), row)| {
            let number = mixed.get(&row.id).copied().unwrap_or_else(|| {
                others += 1;
                2 * others
            });
            let position = (late > 0, number);
            let copy = (
                row.open_state == 2,
                !viewer.own.contains(&row.id),
                row.open_state,
                late == 3,
                row.area_open,
                !viewer.by_region && row.regional,
                position,
            );
            (position, copy, row)
        })
        .collect();
    let mut listed = HashMap::new();
    for (_, copy, row) in &placed {
        if let Some(programme) = row.programme {
            let best = listed.entry(programme).or_insert(*copy);
            *best = (*best).min(*copy);
        }
    }
    placed.retain(|(_, copy, row)| row.programme.is_none_or(|p| listed[&p] == *copy));
    placed.sort_unstable_by_key(|(position, ..)| *position);
    placed.into_iter().map(|(.., row)| row.id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(n: u128) -> Candidate {
        Candidate {
            id: Uuid::from_u128(n),
            programme: None,
            verdict: None,
            unresolved: false,
            open_state: 0,
            area_open: false,
            regional: false,
            week: 1,
            rank: n as i64,
        }
    }

    fn viewer(places: &[(u128, Place)]) -> Viewer<'static> {
        Viewer {
            places: places
                .iter()
                .map(|(n, place)| (Uuid::from_u128(*n), *place))
                .collect(),
            kept: HashSet::new(),
            mix: None,
            gate: GateProfile::default(),
            own: HashSet::new(),
            by_region: false,
        }
    }

    fn numbers(rows: &[Candidate], viewer: &Viewer) -> Vec<u128> {
        let ids = arrange(rows, viewer);
        ids.into_iter().map(|id| id.as_u128()).collect()
    }

    #[test]
    fn what_fits_comes_first_then_the_week_and_what_is_open_or_fails_last() {
        let mut rows: Vec<_> = (1..=9).map(row).collect();
        rows[4].week = 2;
        rows[6].verdict = Some(Verdict::DisabilityOnly);
        let mut me = viewer(&[
            (1, Place::Fails),
            (2, Place::Open),
            (4, Place::MeetsBroadly),
            (5, Place::MeetsSeveral),
            (6, Place::Outside),
            (8, Place::AnotherWay),
        ]);
        assert_eq!(numbers(&rows, &me), [5, 4, 3, 9, 2, 7, 8, 1]);
        // The flag that row 7 is reserved for; else a row the list keeps.
        me.gate.has_disability = Some(true);
        assert_eq!(numbers(&rows, &me), [5, 4, 3, 7, 9, 2, 8, 1]);
        me.gate.has_disability = None;
        me.kept.insert(Uuid::from_u128(7));
        assert_eq!(numbers(&rows, &me), [5, 4, 3, 7, 9, 2, 8, 1]);
        // A verdict that demotes, unless the list keeps the row.
        rows[6].verdict = Some(Verdict::OffTarget);
        assert_eq!(numbers(&rows, &me), [5, 4, 3, 7, 9, 2, 8, 1]);
        me.kept.clear();
        assert_eq!(numbers(&rows, &me), [5, 4, 3, 9, 2, 8, 1]);
        // Another viewer of the same rows.
        assert_eq!(numbers(&rows, &viewer(&[])), [1, 2, 3, 4, 6, 8, 9, 5]);
    }

    #[test]
    fn rows_for_nearly_everybody_take_their_places_between_the_others() {
        let rows: Vec<_> = (1..=9).map(row).collect();
        let mut me = viewer(&[
            (1, Place::Open),
            (7, Place::ForMost),
            (8, Place::ForMost),
            (9, Place::ForMost),
        ]);
        // 10 does not pass the filter: the next takes its place.
        let mix = Mix {
            rows: [9, 10, 7, 8].map(Uuid::from_u128).to_vec(),
            first: 1,
            every: 2,
        };
        me.mix = Some(&mix);
        assert_eq!(numbers(&rows, &me), [2, 9, 3, 4, 7, 5, 6, 8, 1]);
    }

    #[test]
    fn one_copy_is_listed_the_members_own_before_the_nationwide_one() {
        let mut rows: Vec<_> = (1..=3).map(row).collect();
        for copy in &mut rows {
            copy.programme = Some(Uuid::from_u128(9));
        }
        rows[0].regional = true;
        let mut me = viewer(&[]);
        assert_eq!(numbers(&rows, &me), [2]);
        me.by_region = true;
        assert_eq!(numbers(&rows, &me), [1]);
        me.own.insert(Uuid::from_u128(3));
        assert_eq!(numbers(&rows, &me), [3]);
        // Hidden from the member: another copy stands for it.
        me.places.insert(Uuid::from_u128(3), Place::Demoted);
        assert_eq!(numbers(&rows, &me), [1]);
        rows[0].open_state = 2;
        assert_eq!(numbers(&rows, &me), [2]);
    }
}
