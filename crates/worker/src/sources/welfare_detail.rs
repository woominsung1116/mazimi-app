//! The hourly forms job and the daily national detail reader share keys.
//! A spent detail quota must not stop either provider's list pagination.
use std::sync::atomic::{AtomicI32, Ordering};

use anyhow::{ensure, Result};
use chrono::{Datelike, Utc};
use reqwest::RequestBuilder;

use super::http;

static NATIONAL: Limit = Limit::new();
static LOCAL: Limit = Limit::new();

/// The worker holds a singleton scheduler lease. On restart the first
/// request may probe again, but never retry a 429 on that call.
struct Limit(AtomicI32);

impl Limit {
    const fn new() -> Self {
        Self(AtomicI32::new(0))
    }

    fn blocked(&self, day: i32) -> bool {
        self.0.load(Ordering::Relaxed) == day
    }

    fn pause(&self, day: i32) {
        self.0.store(day, Ordering::Relaxed);
    }
}

fn limit(source: &str) -> &'static Limit {
    match source {
        "national_welfare" => &NATIONAL,
        "local_welfare" => &LOCAL,
        _ => unreachable!("only 복지로 detail consumers"),
    }
}

fn today() -> i32 {
    mazimi_core::seoul_date(Utc::now()).num_days_from_ce()
}

pub fn paused(source: &str) -> bool {
    limit(source).blocked(today())
}

fn exhausted(body: &str) -> bool {
    body.contains("LIMITED_NUMBER_OF_SERVICE_REQUESTS_EXCEEDS_ERROR")
        || body.contains("<returnReasonCode>22</returnReasonCode>")
}

pub async fn read(request: RequestBuilder, source: &'static str) -> Result<String> {
    let day = today();
    let budget = limit(source);
    ensure!(
        !budget.blocked(day),
        "{source}: detail requests paused until next KST day"
    );
    let response = http::send(request, source).await.inspect_err(|e| {
        if e.downcast_ref::<http::UpstreamStatus>()
            .is_some_and(|s| s.status == 429)
        {
            budget.pause(day);
        }
    })?;
    let body = http::text(response, source).await?;
    if exhausted(&body) {
        budget.pause(day);
        anyhow::bail!("{source}: daily detail quota exhausted");
    }
    ensure!(
        !body.contains("<cmmMsgHeader>") && !body.contains("<OpenAPI_ServiceResponse>"),
        "{source}: rejected detail request"
    );
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldown_is_per_endpoint_and_expires_at_the_next_korean_date() {
        let a = Limit::new();
        let b = Limit::new();
        a.pause(731);
        assert!(a.blocked(731));
        assert!(!a.blocked(732));
        assert!(!b.blocked(731));
        assert!(!std::ptr::eq(
            limit("local_welfare"),
            limit("national_welfare")
        ));
        assert!(exhausted(
            "<cmmMsgHeader><returnReasonCode>22</returnReasonCode></cmmMsgHeader>"
        ));
        assert!(!exhausted(
            "<wantedDtl><resultCode>0</resultCode></wantedDtl>"
        ));
    }
}
