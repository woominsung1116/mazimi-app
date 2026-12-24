//! Programmes kept in the database but not shown publicly (금융 콘텐츠 운영
//! E안): every row of a source listed in `withheld_program_sources`
//! (migration 20261209800001). Today that is the 금융감독원 bank-product
//! disclosure (`fss_financial`): general deposits, savings and loans. Policy
//! sources (온통청년, 보조금24, …) are never listed, so a government youth
//! finance policy stays public.
//!
//! The `current_programs` view applies this filter, so every read of the view
//! (lists, search, detail, recommendations, the assistant, deadline alerts)
//! leaves these rows out. [`withheld_sql`] is the same condition for the few
//! reads that also see closed rows and so read `programs` itself; a test ties
//! its text to the view's last definition.

/// SQL that is true when the programme row `row` (a table alias such as `p`,
/// or `programs`) belongs to a withheld source. `row` is a constant of the
/// caller, never input.
pub fn withheld_sql(row: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM withheld_program_sources w WHERE w.source_type = {row}.source_type)"
    )
}

/// Why a source is withheld, as stored in `withheld_program_sources.reason`.
pub const GENERAL_FINANCE_PRODUCT: &str = "general_finance_product";

/// The official page a withheld row's reason points to
/// ([`crate::external_info`]), or `None` for an unknown reason.
pub fn official_info_for(reason: &str) -> Option<&'static crate::external_info::ExternalInfo> {
    match reason {
        GENERAL_FINANCE_PRODUCT => Some(&crate::external_info::FSS_FINLIFE),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The view's last definition (the newest migration that defines it)
    /// applies exactly this condition, so the view and the reads of
    /// `programs` never disagree on what is withheld.
    #[test]
    fn the_view_applies_the_same_condition() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../infra/migrations");
        let (_, view) = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "sql"))
            .filter_map(|e| {
                let sql = std::fs::read_to_string(e.path()).ok()?;
                let at = sql.rfind("CREATE OR REPLACE VIEW catalogue_programs")?;
                let view = &sql[at..];
                let view = view[..view.find(';').unwrap_or(view.len())].to_owned();
                Some((e.file_name().to_string_lossy().to_string(), view))
            })
            .max_by(|a, b| a.0.cmp(&b.0))
            .expect("a migration defines catalogue_programs");
        assert!(
            view.contains(&format!("AND NOT {}", withheld_sql("p"))),
            "{view}"
        );
    }

    #[test]
    fn the_finance_reason_points_to_the_official_service() {
        let info = official_info_for(GENERAL_FINANCE_PRODUCT).unwrap();
        assert_eq!(info.url, "https://finlife.fss.or.kr/");
        assert!(official_info_for("other").is_none());
    }
}
