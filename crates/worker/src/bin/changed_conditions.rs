//! Read-only: prints [`mazimi_worker::changed_conditions::list`] as TSV
//! (changed on, source, id, condition, what is odd, title), one line per
//! doubt, and the counts on stderr. Writes nothing.

use anyhow::Context;
use mazimi_worker::{changed_conditions, runtime};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let since = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [flag, day] if flag == "--since" => day
            .parse()
            .context("--since must be a day like 2026-12-01")?,
        _ => anyhow::bail!("Usage: changed-conditions --since YYYY-MM-DD"),
    };
    let pool = runtime::connect_job_pool().await?;
    let (listed, changed) = changed_conditions::list(&pool, since).await?;
    pool.close().await;
    for row in &listed {
        for doubt in &row.doubts {
            println!(
                "{}\t{}\t{}\t{}\t{}\t{}",
                row.changed,
                row.program.source_type,
                row.program.id,
                doubt.condition,
                doubt.why.replace(['\t', '\n', '\r'], " "),
                row.program.title
            );
        }
    }
    eprintln!(
        "{changed} rows new or changed since {since}, {} to look at",
        listed.len()
    );
    Ok(())
}
