//! The rows of several sources that are one programme: what the
//! recommendation list, the catalogue list and the stored field share.
//!
//! Decided from the rows alone. No row is retired and no user data moves
//! because of it (the worker's merge does both).

use crate::{intake_rounds, models::Program, structural::SIDO_COUNT, usefulness};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// A title as copies compare it: letters and digits, a variant in brackets
/// included, except one that only repeats the name ("K-패스(K패스)").
fn name(title: &str) -> String {
    if let Some((head, rest)) = title.trim().split_once('(') {
        if let Some(inside) = rest.strip_suffix(')') {
            if letters(inside) == letters(head) {
                return letters(head);
            }
        }
    }
    letters(title)
}

/// What decides whether two rows are copies.
#[derive(Debug, sqlx::FromRow)]
pub struct Row {
    pub id: Uuid,
    pub source_type: String,
    pub source_id: Option<String>,
    pub title: String,
    pub provider_name: Option<String>,
    pub regions: Option<Vec<String>>,
    pub region_districts: Option<Vec<String>>,
    /// Set on one school's own offer.
    pub university_id: Option<String>,
}

impl Row {
    pub fn of(program: &Program, university_id: Option<&str>) -> Self {
        Self {
            id: program.id,
            source_type: program.source_type.clone(),
            source_id: program.source_id.clone(),
            title: program.title.clone(),
            provider_name: program.provider_name.clone(),
            regions: program.regions.clone(),
            region_districts: program.region_districts.clone(),
            university_id: university_id.map(str::to_owned),
        }
    }
}

/// Each copy with its programme's number: the rows a reviewer recorded as
/// copies ([`intake_rounds::programme`]) and, for the rest, those that state
/// one identity themselves: the same name, the same provider and the whole
/// country. A source with two such rows publishes two programmes under one
/// name, so nothing says which of them the other source's row is: all stay
/// apart. A regional row stays apart too: same-named programmes of two areas
/// are two programmes.
pub fn find(rows: &[Row]) -> HashMap<Uuid, usize> {
    let mut named: HashMap<(String, String), Vec<&Row>> = HashMap::new();
    let mut reviewed: HashMap<usize, Vec<Uuid>> = HashMap::new();
    for row in rows {
        if let Some(programme) =
            intake_rounds::programme(&row.source_type, row.source_id.as_deref())
        {
            reviewed.entry(programme).or_default().push(row.id);
        }
        let nationwide = row
            .regions
            .as_ref()
            .is_some_and(|r| r.is_empty() || r.len() >= SIDO_COUNT)
            && row.region_districts.as_ref().is_none_or(Vec::is_empty);
        // The legal form is no part of a foundation's name.
        let provider = letters(
            &row.provider_name
                .as_deref()
                .unwrap_or_default()
                .replace("(재)", "")
                .replace("재단법인", ""),
        );
        let title = name(&row.title);
        if nationwide && row.university_id.is_none() && !provider.is_empty() && !title.is_empty() {
            named.entry((title, provider)).or_default().push(row);
        }
    }
    let mut programmes: HashMap<Uuid, usize> = HashMap::new();
    let mut count = 0;
    for ids in reviewed.into_values().filter(|ids| ids.len() > 1) {
        programmes.extend(ids.into_iter().map(|id| (id, count)));
        count += 1;
    }
    for rows in named.into_values() {
        let sources: HashSet<&str> = rows.iter().map(|r| r.source_type.as_str()).collect();
        if rows.len() < 2 || sources.len() < rows.len() {
            continue;
        }
        // A third source's row under one of the reviewed names.
        let known = rows.iter().find_map(|r| programmes.get(&r.id).copied());
        let programme = known.unwrap_or(count);
        count += usize::from(known.is_none());
        for row in rows {
            programmes.entry(row.id).or_insert(programme);
        }
    }
    programmes
}

/// Recompute `program_copies` over the current catalogue. Only rows that
/// changed are written; returns how many. Reads short columns only.
pub async fn refresh(connection: &mut sqlx::PgConnection) -> sqlx::Result<u64> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, source_type, source_id, title, provider_name, regions, region_districts,
                university_id
         FROM catalogue_programs",
    )
    .fetch_all(&mut *connection)
    .await?;
    let found = find(&rows);
    // A programme is named by the smallest id of its rows, so the number
    // stays the same between runs.
    let mut names: HashMap<usize, Uuid> = HashMap::new();
    for (id, programme) in &found {
        let name = names.entry(*programme).or_insert(*id);
        *name = (*name).min(*id);
    }
    let (ids, programmes): (Vec<Uuid>, Vec<Uuid>) =
        found.iter().map(|(id, n)| (*id, names[n])).unzip();
    let removed = sqlx::query("DELETE FROM program_copies WHERE NOT program_id = ANY($1)")
        .bind(&ids)
        .execute(&mut *connection)
        .await?
        .rows_affected();
    let written = sqlx::query(
        "INSERT INTO program_copies (program_id, programme)
         SELECT u.id, u.programme FROM UNNEST($1::uuid[], $2::uuid[]) AS u(id, programme)
         JOIN programs p ON p.id = u.id
         ON CONFLICT (program_id) DO UPDATE SET programme = EXCLUDED.programme, computed_at = now()
         WHERE program_copies.programme <> EXCLUDED.programme",
    )
    .bind(&ids)
    .bind(&programmes)
    .execute(&mut *connection)
    .await?
    .rows_affected();
    Ok(removed + written)
}

/// Give the copies of one programme one stored field: the most specific of
/// theirs ([`usefulness::FIELD_POINTS`]; 복지 and 생활 are where the field
/// rules put a row they recognise nothing in). The write path stores each
/// row's own field again when it ingests it, so this runs after it.
pub async fn align_fields(connection: &mut sqlx::PgConnection) -> sqlx::Result<u64> {
    let codes: Vec<&str> = usefulness::FIELD_POINTS.iter().map(|(c, _)| *c).collect();
    Ok(sqlx::query(
        "WITH best AS (
             SELECT c.programme,
                    (array_agg(p.field_category ORDER BY array_position($1::text[], p.field_category)))[1] AS field
             FROM program_copies c JOIN programs p ON p.id = c.program_id
             WHERE p.is_active AND p.field_category IS NOT NULL
             GROUP BY 1
         )
         UPDATE programs p SET field_category = best.field
         FROM program_copies c JOIN best ON best.programme = c.programme
         WHERE p.id = c.program_id AND p.is_active AND p.field_category <> best.field",
    )
    .bind(&codes)
    .execute(connection)
    .await?
    .rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(source: &str, title: &str, provider: &str, regions: &[&str]) -> Row {
        Row {
            id: Uuid::new_v4(),
            source_type: source.into(),
            source_id: Some(Uuid::new_v4().to_string()),
            title: title.into(),
            provider_name: Some(provider.into()),
            regions: Some(regions.iter().map(|r| r.to_string()).collect()),
            region_districts: Some(Vec::new()),
            university_id: None,
        }
    }

    fn one(a: Row, b: Row) -> bool {
        let found = find(&[a, b]);
        found.len() == 2 && found.values().collect::<HashSet<_>>().len() == 1
    }

    /// Production rows of 2026-12-24.
    #[test]
    fn a_bracket_that_repeats_the_name_is_no_variant() {
        let gov = || row("gov_benefits", "K-패스", "국토교통부", &[]);
        let youth = |title, regions| row("youth_center", title, "국토교통부", regions);
        assert!(one(gov(), youth("K-패스(K패스)", &[])));
        assert!(!one(gov(), youth("K-패스", &["busan"])));
        assert!(!one(gov(), gov()));
        let medical = |source, title| row(source, title, "보건복지부", &[]);
        assert!(!one(
            medical("gov_benefits", "의료급여(의료급여건강생활유지비)"),
            medical("national_welfare", "의료급여(요양비)")
        ));
    }
}
