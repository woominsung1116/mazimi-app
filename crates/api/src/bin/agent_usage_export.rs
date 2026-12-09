//! Consented assistant runs for retraining the assistant's model, and nothing
//! else (api::training_export),
//! run on the production host by scripts/agent-usage-export.sh over ssh from
//! the operator's laptop, which keeps the files in
//! `~/.mazimi/training-data` (the host keeps none). The salt comes as the first line on
//! stdin (never on the command line or in the environment).
//!
//! - `agent-usage-export SINCE`: one masked JSON object per line, runs since
//!   SINCE (an RFC 3339 time or a date, 00:00 KST), account numbers salted.
//! - `agent-usage-export SINCE count`: how many runs (no salt read).
//! - `agent-usage-export keep EXPORTED_AT`: the rest of stdin is a stored
//!   export made with the salt. The first stdout line says what to do with
//!   the file: [`KEEP`] followed by the lines that may stay, or [`EXPIRED`]
//!   alone when the file is past its retention (delete it). Anything else
//!   (no marker, a cut-off stream) is a failure.
use anyhow::{bail, Context};
use std::io::BufRead;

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

/// `keep`'s first line: replace the file with the lines after it.
const KEEP: &str = "mazimi-training-keep";
/// `keep`'s only line for a file past its retention: delete the file.
const EXPIRED: &str = "mazimi-training-expired";

enum Mode {
    Export(DateTime<Utc>),
    Count(DateTime<Utc>),
    Keep(DateTime<Utc>),
}

/// The salt line: 32 hex digits, as the script makes it.
fn salt(stdin: &mut impl BufRead) -> anyhow::Result<String> {
    let mut line = String::new();
    stdin.read_line(&mut line)?;
    let salt = line.trim().to_owned();
    if salt.len() != 32 || !salt.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("the first stdin line must be the export's salt (32 hex digits)");
    }
    Ok(salt)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = match args.as_slice() {
        [from] => Mode::Export(since(from)?),
        [from, mode] if mode == "count" => Mode::Count(since(from)?),
        [mode, at] if mode == "keep" => Mode::Keep(
            DateTime::parse_from_rfc3339(at)
                .context("EXPORTED_AT must be an RFC 3339 time")?
                .with_timezone(&Utc),
        ),
        _ => bail!("usage: agent-usage-export SINCE [count] | keep EXPORTED_AT"),
    };
    if let Mode::Keep(at) = mode {
        if api::training_export::expired(at, Utc::now()) {
            println!("{EXPIRED}");
            return Ok(());
        }
    }
    let mut stdin = std::io::stdin().lock();
    let config = DatabaseConfig::from_env(PoolRole::OneShot)?;
    let pool = connect_database(&config).await?;
    eprintln!(
        "agent-usage-export: runs from {} on (the policy's training start)",
        api::training_export::training_start(&pool)
            .await?
            .to_rfc3339()
    );
    match mode {
        Mode::Count(from) => println!("{}", api::training_export::count(&pool, from).await?),
        Mode::Export(from) => {
            // The script makes a fresh salt per export: an account number
            // matches no other export.
            let salt = salt(&mut stdin)?;
            for line in api::training_export::rows(&pool, from, &salt).await? {
                println!("{line}");
            }
        }
        Mode::Keep(_) => {
            let salt = salt(&mut stdin)?;
            let lines = stdin.lines().collect::<Result<Vec<_>, _>>()?;
            let kept = api::training_export::keep(&pool, &salt, &lines).await?;
            println!("{KEEP}");
            for line in kept {
                println!("{line}");
            }
        }
    }
    pool.close().await;
    Ok(())
}
