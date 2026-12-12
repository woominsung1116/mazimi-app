//! Query-scoped graph for the read tool and private retrieval API.
//! A shared node groups evidence, never transfers eligibility or authorizes
//! navigation. Only the ranked, policy-filtered results can enter this graph.
use super::search::{Search, MAX_RESULTS};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

pub async fn retrieve(pool: &PgPool, search: &Search) -> Result<Value, sqlx::Error> {
    let ids: Vec<_> = search
        .results
        .iter()
        .take(MAX_RESULTS)
        .map(|r| r.item.program_id)
        .collect();
    let mut facts = HashMap::new();
    if !ids.is_empty() {
        let sql = include_str!("graph.sql").replace(
            "/*available*/",
            &mazimi_core::currently_available_sql("p.", "now()"),
        );
        facts.extend(
            sqlx::query_as::<_, (Uuid, Value)>(&sql)
                .bind(&ids)
                .fetch_all(pool)
                .await?,
        );
    }
    let mut pages = Vec::new();
    let mut index: BTreeMap<(String, String), BTreeSet<Uuid>> = BTreeMap::new();
    for hit in search.results.iter().take(MAX_RESULTS) {
        let id = hit.item.program_id;
        let Some(mut fact) = facts.remove(&id) else {
            continue;
        };
        let Some(edges) = fact["relations"].as_object_mut() else {
            continue;
        };
        if let Some(group) = hit.study_group {
            edges.insert("study_group".into(), json!(group));
        }
        let workflow =
            mazimi_core::application_workflow::classify(hit.item.application_method.as_deref());
        let channels: Vec<_> = workflow
            .channels
            .iter()
            .filter(|c| c.id != "unknown")
            .map(|c| c.id)
            .collect();
        edges.insert("channel".into(), json!(channels));
        for (kind, values) in edges.iter() {
            let values = values
                .as_array()
                .map_or(std::slice::from_ref(values), Vec::as_slice);
            for value in values
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(24)
            {
                index
                    .entry((kind.clone(), value.to_owned()))
                    .or_default()
                    .insert(id);
            }
        }
        // A detail reference is the only link. Untrusted notice excerpts are
        // data for retrieval and never a tool name, URL or instruction.
        pages.push(json!({
            "program_id":id, "ref":format!("/api/v1/programs/{id}"),
            "title":fact["title"], "source":fact["source"], "deadline":fact["deadline"],
            "excerpt":hit.item.summary_display.as_deref().map(|s| s.chars().take(220).collect::<String>()),
            "topic_match":hit.topic_match, "amount_unregistered":hit.amount_unregistered,
            "outside_region":hit.outside_region,
        }));
    }
    let relations: Vec<_> = index
        .into_iter()
        .map(|((kind, value), ids)| json!({"kind":kind,"value":value,"program_ids":ids}))
        .collect();
    Ok(json!({
        "version":1, "read_only":true, "pages":pages, "relations":relations,
        "unsupported":search.unsupported, "requires_profile":!search.required_profile_fields.is_empty(),
        "partial_match":!search.unmatched_words.is_empty() || search.not_found,
        "eligibility_evaluated":false
    }))
}
