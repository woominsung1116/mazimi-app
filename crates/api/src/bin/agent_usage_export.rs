//! `agent-usage-export SINCE [count]`: consented assistant runs since SINCE,
//! one masked JSON object per line (api::training_export). SINCE is an
//! RFC 3339 time or a date (00:00 KST). Run through
//! scripts/agent-usage-export.sh on the production host.
use anyhow::{bail, Context};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use mazimi_core::{connect_database, DatabaseConfig, PoolRole};

fn since(arg: &str) -> anyhow::Result<DateTime<Utc>> {
    if let Ok(at) = DateTime::parse_from_rfc3339(arg) {
        return Ok(at.with_timezone(&Utc));
    }
    let day = NaiveDate::parse_from_str(arg, "%Y-%m-%d")
        .context("SINCE must be an RFC 3339 time or a date, e.g. 2026-12-09T00:00:00+09:00")?;
    let kst = FixedOffset::east_opt(9 * 3600).expect("valid offset");
    Ok(day
        .and_hms_opt(0, 0, 0)
        .expect("midnight")
        .and_local_timezone(kst)
        .single()
        .expect("fixed offset")
        .with_timezone(&Utc))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (from, count) = match args.as_slice() {
        [from] => (since(from)?, false),
        [from, mode] if mode == "count" => (since(from)?, true),
        _ => bail!("usage: agent-usage-export SINCE [count]"),
    };
    let config = DatabaseConfig::from_env(PoolRole::OneShot)?;
    let pool = connect_database(&config).await?;
    if count {
        println!("{}", api::training_export::count(&pool, from).await?);
    } else {
        // A fresh salt per export: an account number matches no other export.
        let salt = uuid::Uuid::new_v4().simple().to_string();
        for line in api::training_export::rows(&pool, from, &salt).await? {
            println!("{line}");
        }
    }
    pool.close().await;
    Ok(())
}
