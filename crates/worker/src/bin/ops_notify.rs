//! The host's way to tell somebody (`scripts/ops-notify.sh` runs this in a
//! container of its own):
//!
//! - `test`: one message on every configured channel; fails when there is no
//!   channel or one does not work
//! - `open <key> <error|warning> <message>`: opens incident `host:<key>` and
//!   sends it; without a database the message goes straight to the channels
//! - `close <key>`
//! - `backup ok|failed|off`: a backup was made; the state of its off-host copy

use anyhow::{bail, Context, Result};
use mazimi_worker::{
    backup_health::{self, Offsite},
    operations::{self, EventCommand, Severity},
    runtime,
};
use std::time::Duration;
use tracing_subscriber::EnvFilter;

/// The connection is tried many times by default; a report cannot wait.
const DATABASE_LIMIT: Duration = Duration::from_secs(25);
const SEND_LIMIT: Duration = Duration::from_secs(40);

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .with_writer(std::io::stderr)
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["test"] => test().await,
        ["open", key, severity, message] => {
            let severity = match *severity {
                "error" => Severity::Error,
                "warning" => Severity::Warning,
                _ => bail!("severity must be error or warning"),
            };
            open(key, severity, message).await
        }
        ["close", key] => {
            with_database(|pool| async move {
                operations::resolve_event(
                    &pool,
                    &format!("host:{key}"),
                    None,
                    Some("the host reported that it is over"),
                )
                .await
                .map(|_| ())
            })
            .await
        }
        ["backup", offsite] => {
            let offsite = match *offsite {
                "ok" => Offsite::Copied,
                "failed" => Offsite::Failed,
                "off" => Offsite::Off,
                _ => bail!("backup must be ok, failed or off"),
            };
            with_database(|pool| async move { backup_health::record(&pool, offsite).await }).await
        }
        _ => bail!("usage: ops-notify test | open <key> <error|warning> <message> | close <key> | backup ok|failed|off"),
    }
}

async fn with_database<F, Fut>(run: F) -> Result<()>
where
    F: FnOnce(sqlx::PgPool) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    tokio::time::timeout(DATABASE_LIMIT, async {
        run(runtime::connect_job_pool().await?).await
    })
    .await
    .context("the database did not answer in time")?
}

async fn open(key: &str, severity: Severity, message: &str) -> Result<()> {
    let recorded = with_database(|pool| async move {
        operations::record_event(
            &pool,
            &EventCommand {
                fingerprint: &format!("host:{key}"),
                severity,
                component: "host",
                event_type: "host_report",
                subject_type: None,
                subject_id: None,
                message,
                details: serde_json::json!({}),
            },
        )
        .await
        .map(|_| ())
    })
    .await;
    let Err(error) = recorded else {
        // Recorded: the worker sends what this pass does not.
        let _ = tokio::time::timeout(SEND_LIMIT, send_pending()).await;
        return Ok(());
    };
    eprintln!(
        "the incident could not be stored: {}",
        mazimi_worker::error_safety::persisted_error(&error)
    );
    let results = operations::send_to_channels(
        "[마지미 운영] 서버 알림 (DB 연결 안 됨)",
        &format!("{message}\nDB에 연결하지 못해 이 알림을 바로 보냅니다."),
    )
    .await;
    print_results(&results);
    anyhow::ensure!(
        results.iter().any(|(_, result)| result.is_ok()),
        "no alarm channel took the message"
    );
    Ok(())
}

async fn send_pending() -> Result<()> {
    let pool = runtime::connect_job_pool().await?;
    operations::dispatch_pending_from_env(&pool).await?;
    operations::dispatch_email_pending_from_env(&pool).await?;
    Ok(())
}

async fn test() -> Result<()> {
    let results = operations::send_to_channels(
        "[마지미 운영] 알림 시험",
        "알림 채널 시험입니다. 이 메시지가 보이면 운영 알림을 받을 수 있습니다.",
    )
    .await;
    print_results(&results);
    anyhow::ensure!(
        !results.is_empty(),
        "no alarm channel is set: OPS_ALERT_EMAIL_TO or OPS_ALERT_WEBHOOK_URL"
    );
    anyhow::ensure!(
        results.iter().all(|(_, result)| result.is_ok()),
        "a configured alarm channel does not work"
    );
    Ok(())
}

fn print_results(results: &[(&'static str, Result<()>)]) {
    for (channel, result) in results {
        match result {
            Ok(()) => eprintln!("{channel}: sent"),
            Err(error) => eprintln!("{channel}: FAILED: {error:#}"),
        }
    }
}
