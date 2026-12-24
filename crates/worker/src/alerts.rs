//! 마감 D-7/D-3/D-1 알림 생성 + 발송 워커.
//!
//! 동작 원칙:
//! - alert_subscriptions(enabled=true)가 있는 유저 × 해당 마감 프로그램 조합만 처리
//! - (user_id, program_id, alert_type, alert_date) UNIQUE → 앱 안 알림은 프로그램마다 한 줄
//! - 푸시는 유저·하루당 하나로 묶는다: 마감이 여러 개여도 빠지는 프로그램이 없다.
//!   하루 메시지 수 제한은 그날 새로 구독한 프로그램에만 닿는다 (D-1은 예외)
//! - 푸시 상태는 alert_deliveries.push_state에 남긴다. 어느 채널도 받지 않은 것이
//!   확실한 메시지만 다음 시간에 다시 보내고, 받았을 수도 있는 메시지는 다시 보내지 않는다
//! - 발송 시간대: 09:00~20:59 KST 밖에서는 생성·발송 모두 하지 않는다
//! - 재시도 때도 구독·신청 상태·알림 설정을 다시 읽는다

use anyhow::Result;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, Timelike, Utc};
use sqlx::{FromRow, PgPool};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

use crate::notifications::{Delivery, NotificationPayload, Notifier};

/// 유저 한 명이 하루에 받는 최대 메시지 수
const DAILY_MESSAGE_LIMIT: i64 = 2;

/// 한 알림을 보내 보는 최대 횟수 (매시간 한 번): 09시부터 20시까지 하루 전부.
/// An outage of the provider or a refused credential may take hours to end, and
/// a D-1 alert has no later day.
pub const MAX_PUSH_ATTEMPTS: i16 = 12;

/// A claim older than this lost its worker before the outcome was recorded.
const CLAIM_MINUTES: i32 = 30;

/// KST 발송 허용 시간대 (시 단위, 양끝 포함). 자정 직후의 일괄 발송은 사용자가
/// 구독한 정보라도 야간 광고성 전송 제한(정보통신망법 §50③, 21~08시)과 충돌하므로
/// 09:00~20:59 KST에만 생성·발송한다. 매시간 cron은 이 창 밖에서는 아무 일도 하지 않는다.
const DELIVERY_WINDOW_HOURS_KST: std::ops::RangeInclusive<u32> = 9..=20;

/// What one run did, in messages.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AlertRun {
    pub sent: usize,
    /// No channel took it: tried again next hour.
    pub retrying: usize,
    /// Never to be sent: refused, unconfirmed, or out of attempts.
    pub gave_up: usize,
}

/// D-7, D-3, D-1 알림을 기록하고 유저별로 묶어 발송한다. 매시간 호출된다.
pub async fn generate_deadline_alerts<N: Notifier>(
    pool: &PgPool,
    notifier: &N,
) -> Result<AlertRun> {
    run_at(pool, notifier, &Utc::now).await
}

async fn run_at<N: Notifier>(
    pool: &PgPool,
    notifier: &N,
    clock: &(dyn Fn() -> DateTime<Utc> + Sync),
) -> Result<AlertRun> {
    let mut run = AlertRun::default();
    let now = clock();
    if !within_delivery_window(now) {
        tracing::debug!("outside the KST delivery window; deadline alerts deferred");
        return Ok(run);
    }
    let today = seoul_date(now);
    run.gave_up += close_stale(pool, today, now).await?;

    // The soonest deadline first: it leads the message.
    let mut users: BTreeMap<Uuid, Vec<(i64, AlertCandidate)>> = BTreeMap::new();
    for days_left in [1i64, 3, 7] {
        let candidates: Vec<AlertCandidate> = sqlx::query_as(DEADLINE_CANDIDATES_SQL)
            .bind(today + Duration::days(days_left))
            .fetch_all(pool)
            .await?;
        for candidate in candidates {
            users
                .entry(candidate.user_id)
                .or_default()
                .push((days_left, candidate));
        }
    }
    for (user_id, due) in users {
        // A long run must not reach into the night.
        if !within_delivery_window(clock()) {
            break;
        }
        let Some((message_id, claimed)) = claim(pool, user_id, today, clock(), due).await? else {
            continue;
        };
        let mut outcomes = Vec::new();
        // Kakao may have delivered what a push receipt refuses later.
        let push_only = claimed.iter().all(|(_, c)| c.phone.is_none());
        for mut payload in payloads(&claimed) {
            payload.message_id = push_only.then_some(message_id);
            payload.ttl_secs = seconds_left_today(clock());
            outcomes.push(notifier.deliver(&payload).await);
        }
        let outcome = crate::notifications::combine(&outcomes);
        let state = settle(pool, message_id, outcome, clock()).await?;
        match state {
            Some("sent") => run.sent += 1,
            Some("pending") => run.retrying += 1,
            Some("failed") => run.gave_up += 1,
            _ => {}
        }
        tracing::info!(%user_id, programs = claimed.len(), ?outcome, state, "deadline message");
    }
    tracing::info!(?run, "deadline alert run complete");
    Ok(run)
}

/// Ends what can no longer be sent: an unsent alert of an earlier day, and a
/// claim whose worker stopped before recording the outcome (it may have been
/// delivered). An alert its user applied for or turned off meanwhile is
/// `withdrawn`, which is no failure. Returns the number of messages given up.
async fn close_stale(pool: &PgPool, today: NaiveDate, now: DateTime<Utc>) -> Result<usize> {
    let closed: Vec<Option<Uuid>> = sqlx::query_scalar(
        "WITH closed AS ( \
             UPDATE alert_deliveries d \
                SET push_state=CASE WHEN push_state='pending' AND NOT ( \
                        EXISTS (SELECT 1 FROM alert_subscriptions s \
                                 WHERE s.user_id=d.user_id AND s.program_id=d.program_id AND s.enabled) \
                        AND NOT EXISTS (SELECT 1 FROM user_program_states ups \
                                 WHERE ups.user_id=d.user_id AND ups.program_id=d.program_id \
                                   AND ups.state IN ('applied','waiting','received','abandoned')) \
                        AND NOT EXISTS (SELECT 1 FROM notification_preferences pref \
                                 WHERE pref.user_id=d.user_id \
                                   AND NOT (COALESCE(pref.notify_deadline, true) \
                                       AND (COALESCE(pref.channel_push, true) OR COALESCE(pref.channel_kakao, false)))) \
                    ) THEN 'withdrawn' ELSE 'failed' END, \
                    push_updated_at=$2 \
              WHERE (push_state='pending' AND alert_date < $1) \
                 OR (push_state='sending' AND push_updated_at < $2 - make_interval(mins => $3)) \
             RETURNING push_state, push_message_id) \
         SELECT push_message_id FROM closed WHERE push_state='failed'",
    )
    .bind(today)
    .bind(now)
    .bind(CLAIM_MINUTES)
    .fetch_all(pool)
    .await?;
    // An alert held back by the daily limit has no message.
    let messages: std::collections::BTreeSet<Uuid> = closed.into_iter().flatten().collect();
    Ok(messages.len())
}

/// Records the user's alerts of today and claims the unsent ones as one
/// message, in one transaction under the user's lock: overlapping runs never
/// claim an alert twice. `None` when there is nothing to send.
async fn claim(
    pool: &PgPool,
    user_id: Uuid,
    today: NaiveDate,
    now: DateTime<Utc>,
    due: Vec<(i64, AlertCandidate)>,
) -> Result<Option<(Uuid, Vec<(i64, AlertCandidate)>)>> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    for (days_left, candidate) in &due {
        sqlx::query(
            "INSERT INTO alert_deliveries \
                 (id, user_id, program_id, alert_type, alert_date, in_app_visible, push_state, push_updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, 'pending', $7) \
             ON CONFLICT (user_id, program_id, alert_type, alert_date) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(user_id)
        .bind(candidate.program_id)
        .bind(format!("d{days_left}"))
        .bind(today)
        .bind(candidate.in_app_visible)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    let open: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT program_id, alert_type FROM alert_deliveries \
          WHERE user_id=$1 AND alert_date=$2 AND push_state='pending'",
    )
    .bind(user_id)
    .bind(today)
    .fetch_all(&mut *tx)
    .await?;
    // Only what is still due: an alert whose programme was applied to since
    // the first try is not in `due` any more.
    let claimed: Vec<(i64, AlertCandidate)> = due
        .into_iter()
        .filter(|(days_left, c)| open.contains(&(c.program_id, format!("d{days_left}"))))
        .collect();
    let messages_today: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT push_message_id) FROM alert_deliveries \
          WHERE user_id=$1 AND alert_date=$2 AND push_state IN ('sending','sent')",
    )
    .bind(user_id)
    .bind(today)
    .fetch_one(&mut *tx)
    .await?;
    let soonest = claimed.first().map(|(days_left, _)| *days_left);
    if soonest.is_none_or(|days_left| daily_limit_reached(messages_today, days_left)) {
        tx.commit().await?;
        return Ok(None);
    }
    let message_id = Uuid::new_v4();
    let (programs, kinds): (Vec<Uuid>, Vec<String>) = claimed
        .iter()
        .map(|(days_left, c)| (c.program_id, format!("d{days_left}")))
        .unzip();
    sqlx::query(
        "UPDATE alert_deliveries a \
            SET push_state='sending', push_attempts=push_attempts+1, push_message_id=$3, push_updated_at=$4 \
           FROM unnest($5::uuid[], $6::text[]) AS t(program_id, alert_type) \
          WHERE a.user_id=$1 AND a.alert_date=$2 AND a.push_state='pending' \
            AND a.program_id=t.program_id AND a.alert_type=t.alert_type",
    )
    .bind(user_id)
    .bind(today)
    .bind(message_id)
    .bind(now)
    .bind(programs)
    .bind(kinds)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some((message_id, claimed)))
}

/// Records the outcome of a claimed message and returns its new state: only
/// one no channel took goes back to `pending`, up to [`MAX_PUSH_ATTEMPTS`].
async fn settle(
    pool: &PgPool,
    message_id: Uuid,
    outcome: Delivery,
    now: DateTime<Utc>,
) -> Result<Option<&'static str>> {
    let state = match outcome {
        Delivery::Accepted => "sent",
        Delivery::NoChannel => "no_channel",
        Delivery::NotAccepted => "pending",
        Delivery::Failed => "failed",
    };
    let states: Vec<String> = sqlx::query_scalar(
        "UPDATE alert_deliveries \
            SET push_state=CASE WHEN $2='pending' AND push_attempts >= $3 THEN 'failed' ELSE $2 END, \
                push_updated_at=$4 \
          WHERE push_message_id=$1 AND push_state='sending' RETURNING push_state",
    )
    .bind(message_id)
    .bind(state)
    .bind(MAX_PUSH_ATTEMPTS)
    .bind(now)
    .fetch_all(pool)
    .await?;
    // Alerts first due in a later hour may still have tries left.
    Ok(["pending", "sent", "failed", "no_channel"]
        .into_iter()
        .find(|state| states.iter().any(|s| s == state)))
}

/// Corrects the alerts of messages a provider took and then refused in its
/// receipts, once no device of the message got it or may still get it: back to
/// `pending` for the next hourly run of the same day when a retry can help,
/// else to what became of it. Reads the stored receipts, so whatever an
/// earlier check left undone is done now; a ticket waits at most 48 hours for
/// its receipt, which bounds the days looked at.
pub async fn correct_refused(pool: &PgPool) -> Result<u64> {
    Ok(sqlx::query(
        "UPDATE alert_deliveries d \
            SET push_state=CASE \
                    WHEN o.retry AND d.push_attempts < $2 THEN 'pending' \
                    WHEN o.gone THEN 'no_channel' ELSE 'failed' END, \
                push_updated_at=now() \
           FROM (SELECT message_id, \
                        bool_or(error_detail = ANY($1)) IS TRUE AS retry, \
                        bool_and(status='device_not_registered') AS gone \
                   FROM expo_push_tickets \
                  WHERE message_id IN (SELECT push_message_id FROM alert_deliveries \
                                        WHERE push_state='sent' AND alert_date >= current_date - 3) \
                  GROUP BY message_id \
                 HAVING NOT bool_or(status IN ('ok','pending') \
                                    OR error_detail IS NOT DISTINCT FROM 'ReceiptUnavailable')) o \
          WHERE d.push_message_id=o.message_id AND d.push_state='sent'",
    )
    .bind(crate::notifications::expo_push::RETRYABLE_ERRORS.as_slice())
    .bind(MAX_PUSH_ATTEMPTS)
    .execute(pool)
    .await?
    .rows_affected())
}

/// alert_subscriptions 조회 결과 행.
#[derive(Debug, Clone, FromRow)]
struct AlertCandidate {
    user_id: Uuid,
    program_id: Uuid,
    /// users.phone (없으면 None)
    phone: Option<String>,
    /// programs.title
    title: String,
    expo_tokens: Vec<String>,
    in_app_visible: bool,
    /// programs.benefit_amount_monthly (원 단위 정수)
    benefit_amount_monthly: Option<i32>,
    /// programs.deadline_at (우선) 또는 application_end_at
    effective_deadline: Option<DateTime<Utc>>,
}

const DEADLINE_CANDIDATES_SQL: &str = r#"
        SELECT
            asub.user_id,
            asub.program_id,
            CASE WHEN COALESCE(pref.channel_kakao, false) THEN u.phone ELSE NULL END AS phone,
            CASE WHEN COALESCE(pref.channel_push, true) THEN ARRAY(
                SELECT pt.token FROM push_tokens pt WHERE pt.user_id=u.id
                ORDER BY pt.updated_at DESC
            ) ELSE ARRAY[]::text[] END AS expo_tokens,
            COALESCE(pref.channel_in_app, true) AS in_app_visible,
            p.title,
            -- A corporate offer's amount is no support money: never in a push.
            CASE WHEN p.program_type = 'corporate_benefit' THEN NULL
                 ELSE p.benefit_amount_monthly END AS benefit_amount_monthly,
            LEAST(p.deadline_at, p.application_end_at, p.benefit_valid_until) AS effective_deadline
        FROM alert_subscriptions asub
        JOIN current_programs p ON p.id = asub.program_id
        JOIN users    u ON u.id = asub.user_id
        LEFT JOIN notification_preferences pref ON pref.user_id = u.id
        WHERE asub.enabled = true
          AND COALESCE(pref.notify_deadline, true)
          AND (COALESCE(pref.channel_in_app, true) OR COALESCE(pref.channel_push, true) OR COALESCE(pref.channel_kakao, false))
          AND NOT EXISTS (SELECT 1 FROM user_program_states ups WHERE ups.user_id=u.id AND ups.program_id=p.id AND ups.state IN ('applied','waiting','received','abandoned'))
          -- Nobody can apply yet: a later alert day, or a later hour of the
          -- opening day, tells it.
          AND (p.application_start_at IS NULL OR p.application_start_at <= now())
          -- The KST day of the last open second: an end at 24:00 KST is
          -- that day's deadline (the list's seoul_date(deadline - 1s)).
          AND DATE(
                (LEAST(p.deadline_at, p.application_end_at, p.benefit_valid_until) - interval '1 second')
                    AT TIME ZONE 'Asia/Seoul'
              ) = $1
        "#;

/// 마감 표현 문자열 (예: "7일 후", "내일")
fn deadline_label(days_left: i64) -> String {
    match days_left {
        1 => "내일".to_string(),
        n => format!("{n}일 후"),
    }
}

/// "'제목'", or "'제목' 외 2건" for several.
fn quoted(programs: &[&AlertCandidate]) -> String {
    let first = programs.first().map_or("", |c| c.title.as_str());
    match programs.len() {
        0 | 1 => format!("'{first}'"),
        n => format!("'{first}' 외 {}건", n - 1),
    }
}

/// The payloads of one message: one push for everything due, and one 카카오
/// 알림톡 per deadline day, since its registered template names one day.
fn payloads(claimed: &[(i64, AlertCandidate)]) -> Vec<NotificationPayload> {
    if let [(days_left, only)] = claimed {
        return vec![build_payload(only, *days_left)];
    }
    let mut days: BTreeMap<i64, Vec<&AlertCandidate>> = BTreeMap::new();
    for (days_left, candidate) in claimed {
        days.entry(*days_left).or_default().push(candidate);
    }
    let Some((&soonest, lead)) = days
        .iter()
        .next()
        .and_then(|(day, programs)| Some((day, programs.first()?)))
    else {
        return Vec::new();
    };
    let (title, due) = if days.len() == 1 {
        let label = deadline_label(soonest);
        (
            format!("마지미 마감 알림 ({label})"),
            format!("{label} 마감! {}", quoted(&days[&soonest])),
        )
    } else {
        let parts: Vec<String> = days
            .iter()
            .map(|(day, programs)| format!("{} 마감 {}", deadline_label(*day), quoted(programs)))
            .collect();
        ("마지미 마감 알림".to_string(), parts.join(", "))
    };
    let mut out = vec![NotificationPayload {
        phone: None,
        title,
        body: format!("{due}에 지원하지 않으면 혜택을 놓칠 수 있어요."),
        // The tap opens the soonest one; the rest are in the app's notices.
        ..build_payload(lead, soonest)
    }];
    for (day, programs) in &days {
        let Some(first) = programs.first().filter(|c| c.phone.is_some()) else {
            continue;
        };
        let mut kakao = build_payload(first, *day);
        kakao.expo_tokens.clear();
        if programs.len() > 1 {
            let name = format!("{} 외 {}건", first.title, programs.len() - 1);
            kakao
                .template_vars
                .insert("#{프로그램명}".to_string(), name);
            // One amount would read as the sum of several programmes.
            kakao.template_vars.remove("#{혜택금액}");
        }
        out.push(kakao);
    }
    out
}

/// `AlertCandidate`로부터 `NotificationPayload`를 조립한다.
/// 카카오 템플릿 변수와 FCM 본문을 동시에 구성한다.
fn build_payload(c: &AlertCandidate, days_left: i64) -> NotificationPayload {
    // 카카오 템플릿 코드: DEADLINE_D7 / DEADLINE_D3 / DEADLINE_D1
    let template_code = format!("DEADLINE_D{}", days_left);

    let deadline_label = deadline_label(days_left);

    // 혜택 금액 문자열 (없으면 빈 문자열)
    let benefit_str = c
        .benefit_amount_monthly
        .filter(|amt| *amt > 0)
        .map(|amt| {
            if amt % 10_000 == 0 {
                format!("월 {}만원", amt / 10_000)
            } else {
                format!("월 {}원", amt)
            }
        })
        .unwrap_or_default();

    // 알림 본문: 행동경제학 손실 프레이밍 적용
    let body = if benefit_str.is_empty() {
        format!(
            "{} 마감! '{}'에 지원하지 않으면 혜택을 놓칠 수 있어요.",
            deadline_label, c.title
        )
    } else {
        format!(
            "{} 마감! '{}' {} 혜택이 {} 사라질 수 있어요.",
            deadline_label, c.title, benefit_str, deadline_label
        )
    };

    // 카카오 템플릿 변수 치환 맵
    let mut template_vars = HashMap::new();
    template_vars.insert("#{프로그램명}".to_string(), c.title.clone());
    template_vars.insert("#{마감시점}".to_string(), deadline_label.clone());
    if !benefit_str.is_empty() {
        template_vars.insert("#{혜택금액}".to_string(), benefit_str);
    }
    if let Some(deadline) = c.effective_deadline {
        template_vars.insert(
            "#{마감일}".to_string(),
            // The same last-open-second day the candidate query matched.
            (deadline - Duration::seconds(1))
                .with_timezone(&seoul_offset())
                .format("%m월 %d일")
                .to_string(),
        );
    }

    NotificationPayload {
        user_id: c.user_id,
        phone: c.phone.clone(),
        expo_tokens: c.expo_tokens.clone(),
        kind: "program_deadline",
        program_id: Some(c.program_id),
        conversation_id: None,
        message_id: None,
        ttl_secs: 86_400,
        template_code,
        title: format!("마지미 마감 알림 ({})", deadline_label),
        body,
        template_vars,
    }
}

fn seoul_offset() -> FixedOffset {
    FixedOffset::east_opt(9 * 60 * 60).expect("valid KST offset")
}

fn seoul_date(now: DateTime<Utc>) -> NaiveDate {
    now.with_timezone(&seoul_offset()).date_naive()
}

/// Seconds to the next Korean midnight, when "내일" and "3일 후" stop being
/// true: a phone that was off gets no alert that names the wrong day.
fn seconds_left_today(now: DateTime<Utc>) -> u64 {
    let local = now.with_timezone(&seoul_offset());
    u64::from(86_400 - local.num_seconds_from_midnight())
}

/// True between 09:00 and 20:59 Korean time, the only hours alerts may leave.
fn within_delivery_window(now: DateTime<Utc>) -> bool {
    DELIVERY_WINDOW_HOURS_KST.contains(&now.with_timezone(&seoul_offset()).hour())
}

/// D-1 is the last chance to act, so a message with one bypasses the daily cap.
fn daily_limit_reached(messages_today: i64, soonest: i64) -> bool {
    soonest != 1 && messages_today >= DAILY_MESSAGE_LIMIT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadline_day_changes_at_korean_midnight() {
        let before = "2026-10-01T14:59:59Z".parse::<DateTime<Utc>>().unwrap();
        let after = "2026-10-01T15:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(seoul_date(before).to_string(), "2026-10-01");
        assert_eq!(seoul_date(after).to_string(), "2026-10-02");
    }

    #[test]
    fn alerts_leave_only_between_nine_and_twenty_one_korean_time() {
        let at = |utc: &str| within_delivery_window(utc.parse::<DateTime<Utc>>().unwrap());
        assert!(!at("2026-10-01T15:00:00Z"), "00:00 KST");
        assert!(!at("2026-10-01T23:59:59Z"), "08:59 KST");
        assert!(at("2026-10-02T00:00:00Z"), "09:00 KST");
        assert!(at("2026-10-02T03:30:00Z"), "12:30 KST");
        assert!(at("2026-10-02T11:59:59Z"), "20:59 KST");
        assert!(!at("2026-10-02T12:00:00Z"), "21:00 KST");
    }

    #[test]
    fn last_chance_alert_is_exempt_from_the_daily_cap() {
        assert!(daily_limit_reached(DAILY_MESSAGE_LIMIT, 3));
        assert!(daily_limit_reached(DAILY_MESSAGE_LIMIT, 7));
        assert!(!daily_limit_reached(DAILY_MESSAGE_LIMIT - 1, 3));
        assert!(!daily_limit_reached(DAILY_MESSAGE_LIMIT, 1));
        assert!(!daily_limit_reached(DAILY_MESSAGE_LIMIT + 5, 1));
    }

    #[test]
    fn deadline_payload_reaches_devices_and_opens_its_program() {
        let candidate = AlertCandidate {
            user_id: Uuid::new_v4(),
            program_id: Uuid::new_v4(),
            phone: None,
            in_app_visible: true,
            expo_tokens: vec![
                "ExpoPushToken[fixture-one]".into(),
                "ExpoPushToken[fixture-two]".into(),
            ],
            title: "마감 알림 테스트".into(),
            benefit_amount_monthly: Some(300_000),
            effective_deadline: Some("2026-10-01T16:00:00Z".parse().unwrap()),
        };
        let payload = build_payload(&candidate, 1);
        assert_eq!(payload.program_id, Some(candidate.program_id));
        assert_eq!(payload.expo_tokens, candidate.expo_tokens);
        assert_eq!(payload.phone, None);
        assert_eq!(payload.template_vars["#{마감일}"], "10월 02일");
        assert!(payload.body.contains("월 30만원"));
    }
    /// The alert day is the KST day of the last open second: an end at
    /// 24:00 KST (00:00 of the next day) is that day's deadline, as on the
    /// list (`seoul_date(deadline - 1s)`); 23:59:59 KST stays the same day.
    #[tokio::test]
    async fn the_alert_day_is_the_last_open_kst_day() {
        let database_url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&database_url)
            .await
            .expect("isolated test database is required");
        let mut tx = pool.begin().await.unwrap();
        let user_id = Uuid::new_v4();
        sqlx::query("INSERT INTO users(id) VALUES($1)")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        let target = seoul_date(Utc::now()) + Duration::days(3);
        let kst = |day: NaiveDate, h: u32, m: u32, s: u32| {
            day.and_hms_opt(h, m, s)
                .unwrap()
                .and_local_timezone(seoul_offset())
                .unwrap()
                .with_timezone(&Utc)
        };
        let next = target + Duration::days(1);
        for (deadline, expected) in [
            (kst(next, 0, 0, 0), true),
            (kst(target, 23, 59, 59), true),
            (kst(next, 0, 0, 1), false),
        ] {
            let program_id = Uuid::new_v4();
            sqlx::query("INSERT INTO programs(id,program_type,source_type,title,deadline_at) VALUES($1,'welfare','manual','알림 날짜 검증',$2)")
                .bind(program_id).bind(deadline).execute(&mut *tx).await.unwrap();
            sqlx::query("INSERT INTO alert_subscriptions(user_id,program_id) VALUES($1,$2)")
                .bind(user_id)
                .bind(program_id)
                .execute(&mut *tx)
                .await
                .unwrap();
            let rows: Vec<AlertCandidate> = sqlx::query_as(DEADLINE_CANDIDATES_SQL)
                .bind(target)
                .fetch_all(&mut *tx)
                .await
                .unwrap();
            assert_eq!(
                rows.iter().any(|r| r.program_id == program_id),
                expected,
                "{deadline}"
            );
        }
        tx.rollback().await.unwrap();
        pool.close().await;
    }

    #[tokio::test]
    async fn deadline_candidates_respect_preferences_and_catalogue_visibility() {
        let database_url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&database_url)
            .await
            .expect("isolated test database is required");
        let mut tx = pool.begin().await.unwrap();
        let user_id = Uuid::new_v4();
        let program_id = Uuid::new_v4();
        let target = seoul_date(Utc::now()) + Duration::days(3);
        let deadline = target
            .and_hms_opt(1, 0, 0)
            .unwrap()
            .and_local_timezone(seoul_offset())
            .unwrap()
            .with_timezone(&Utc);
        sqlx::query("INSERT INTO users(id,phone) VALUES($1,'01000000000')")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO programs(id,program_type,source_type,title,deadline_at) VALUES($1,'welfare','manual','알림 회귀 테스트',$2)")
            .bind(program_id).bind(deadline).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO alert_subscriptions(user_id,program_id) VALUES($1,$2)")
            .bind(user_id)
            .bind(program_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        let tokens = vec![
            format!("ExpoPushToken[{}]", Uuid::new_v4().simple()),
            format!("ExpoPushToken[{}]", Uuid::new_v4().simple()),
        ];
        for token in &tokens {
            sqlx::query("INSERT INTO push_tokens(user_id,token,platform) VALUES($1,$2,'android')")
                .bind(user_id)
                .bind(token)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        // Missing preferences follows schema defaults: push enabled, Kakao opt-in.
        let rows: Vec<AlertCandidate> = sqlx::query_as(DEADLINE_CANDIDATES_SQL)
            .bind(target)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        let row = rows.iter().find(|r| r.user_id == user_id).unwrap();
        assert_eq!(row.expo_tokens.len(), 2);
        assert!(tokens.iter().all(|token| row.expo_tokens.contains(token)));
        assert!(row.phone.is_none());
        assert!(row.in_app_visible);
        // A corporate offer's amount never reaches the push text.
        sqlx::query("UPDATE programs SET benefit_amount_monthly=50000 WHERE id=$1")
            .bind(program_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        for (program_type, amount) in [("welfare", Some(50_000)), ("corporate_benefit", None)] {
            sqlx::query("UPDATE programs SET program_type=$2 WHERE id=$1")
                .bind(program_id)
                .bind(program_type)
                .execute(&mut *tx)
                .await
                .unwrap();
            let rows: Vec<AlertCandidate> = sqlx::query_as(DEADLINE_CANDIDATES_SQL)
                .bind(target)
                .fetch_all(&mut *tx)
                .await
                .unwrap();
            let row = rows.iter().find(|r| r.user_id == user_id).unwrap();
            assert_eq!(row.benefit_amount_monthly, amount, "{program_type}");
        }
        sqlx::query(
            "UPDATE programs SET program_type='welfare', benefit_amount_monthly=NULL WHERE id=$1",
        )
        .bind(program_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO notification_preferences(user_id,channel_push,channel_kakao,channel_in_app) VALUES($1,false,true,false)")
            .bind(user_id).execute(&mut *tx).await.unwrap();
        let rows: Vec<AlertCandidate> = sqlx::query_as(DEADLINE_CANDIDATES_SQL)
            .bind(target)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        let row = rows.iter().find(|r| r.user_id == user_id).unwrap();
        assert!(row.expo_tokens.is_empty());
        assert!(!row.in_app_visible);
        assert_eq!(row.phone.as_deref(), Some("01000000000"));
        sqlx::query("UPDATE notification_preferences SET notify_deadline=false WHERE user_id=$1")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        let rows: Vec<AlertCandidate> = sqlx::query_as(DEADLINE_CANDIDATES_SQL)
            .bind(target)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert!(!rows.iter().any(|r| r.user_id == user_id));
        sqlx::query("UPDATE notification_preferences SET notify_deadline=true WHERE user_id=$1")
            .bind(user_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        for status in ["review_required", "closed"] {
            sqlx::query("UPDATE programs SET program_status=$2 WHERE id=$1")
                .bind(program_id)
                .bind(status)
                .execute(&mut *tx)
                .await
                .unwrap();
            let rows: Vec<AlertCandidate> = sqlx::query_as(DEADLINE_CANDIDATES_SQL)
                .bind(target)
                .fetch_all(&mut *tx)
                .await
                .unwrap();
            assert!(!rows.iter().any(|r| r.user_id == user_id));
        }
        sqlx::query("UPDATE programs SET program_status='active', deadline_at=now()-interval '1 day' WHERE id=$1")
            .bind(program_id).execute(&mut *tx).await.unwrap();
        let rows: Vec<AlertCandidate> = sqlx::query_as(DEADLINE_CANDIDATES_SQL)
            .bind(target)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert!(!rows.iter().any(|r| r.user_id == user_id));
        tx.rollback().await.unwrap();
        pool.close().await;
    }

    /// Records what it is given and answers from a script; the last answer
    /// repeats. Nothing leaves the process.
    struct FakeNotifier {
        answers: std::sync::Mutex<Vec<Delivery>>,
        sent: std::sync::Mutex<Vec<NotificationPayload>>,
    }

    impl FakeNotifier {
        fn answering(answers: &[Delivery]) -> Self {
            Self {
                answers: std::sync::Mutex::new(answers.to_vec()),
                sent: Default::default(),
            }
        }

        /// The messages of one user (other tests share the database).
        fn to(&self, user: Uuid) -> Vec<NotificationPayload> {
            let sent = self.sent.lock().unwrap();
            sent.iter().filter(|p| p.user_id == user).cloned().collect()
        }
    }

    impl Notifier for FakeNotifier {
        async fn deliver(&self, payload: &NotificationPayload) -> Delivery {
            self.sent.lock().unwrap().push(payload.clone());
            let mut answers = self.answers.lock().unwrap();
            if answers.len() > 1 {
                answers.remove(0)
            } else {
                answers[0]
            }
        }
    }

    static DATABASE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    struct Fixture {
        pool: PgPool,
        user: Uuid,
        programs: Vec<Uuid>,
        /// 09:00 KST of a day far from any other fixture.
        nine: DateTime<Utc>,
    }

    impl Fixture {
        async fn new() -> Self {
            let database_url = std::env::var("TEST_DATABASE_URL")
                .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
            let pool = sqlx::postgres::PgPoolOptions::new()
                .max_connections(3)
                .connect(&database_url)
                .await
                .expect("isolated test database is required");
            let user = Uuid::new_v4();
            sqlx::query("INSERT INTO users(id) VALUES($1)")
                .bind(user)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO push_tokens(user_id,token,platform) VALUES($1,$2,'android')")
                .bind(user)
                .bind(format!("ExpoPushToken[{}]", user.simple()))
                .execute(&pool)
                .await
                .unwrap();
            let day = seoul_date(Utc::now()) + Duration::days(4000);
            let nine = day
                .and_hms_opt(9, 0, 0)
                .unwrap()
                .and_local_timezone(seoul_offset())
                .unwrap()
                .with_timezone(&Utc);
            Self {
                pool,
                user,
                programs: Vec::new(),
                nine,
            }
        }

        /// A subscribed programme that closes `days` after the fixture's day.
        async fn due_in(&mut self, days: i64, title: &str) -> Uuid {
            let id = Uuid::new_v4();
            sqlx::query("INSERT INTO programs(id,program_type,source_type,title,deadline_at) VALUES($1,'welfare','manual',$2,$3)")
                .bind(id)
                .bind(title)
                .bind(self.nine + Duration::days(days))
                .execute(&self.pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO alert_subscriptions(user_id,program_id) VALUES($1,$2)")
                .bind(self.user)
                .bind(id)
                .execute(&self.pool)
                .await
                .unwrap();
            self.programs.push(id);
            id
        }

        async fn run(&self, notifier: &FakeNotifier, hours: i64) -> AlertRun {
            let now = self.nine + Duration::hours(hours);
            run_at(&self.pool, notifier, &move || now).await.unwrap()
        }

        async fn states(&self) -> Vec<(String, i16)> {
            sqlx::query_as("SELECT push_state, push_attempts FROM alert_deliveries WHERE user_id=$1 ORDER BY push_state, push_attempts")
                .bind(self.user)
                .fetch_all(&self.pool)
                .await
                .unwrap()
        }

        async fn finish(self) {
            sqlx::query("DELETE FROM users WHERE id=$1")
                .bind(self.user)
                .execute(&self.pool)
                .await
                .unwrap();
            sqlx::query("DELETE FROM programs WHERE id=ANY($1)")
                .bind(&self.programs)
                .execute(&self.pool)
                .await
                .unwrap();
            self.pool.close().await;
        }
    }

    /// Audit A3: 254 of 329 dated programmes end on one day; a user with
    /// four of them due was told of two. Now one message names them all.
    #[tokio::test]
    async fn deadlines_that_share_a_day_go_out_in_one_message() {
        let _guard = DATABASE.lock().await;
        let mut fx = Fixture::new().await;
        for title in ["가 지원", "나 지원", "다 지원"] {
            fx.due_in(7, title).await;
        }
        let soonest = fx.due_in(3, "라 지원").await;
        let notifier = FakeNotifier::answering(&[Delivery::Accepted]);
        let run = fx.run(&notifier, 0).await;
        assert_eq!((run.sent, run.gave_up), (1, 0));
        let sent = notifier.to(fx.user);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].program_id, Some(soonest));
        assert!(sent[0]
            .body
            .starts_with("3일 후 마감 '라 지원', 7일 후 마감 '"));
        assert!(sent[0].body.contains("' 외 2건에 지원하지 않으면"));
        assert_eq!(fx.states().await, vec![("sent".to_string(), 1); 4]);
        // The hourly rerun sends nothing again.
        fx.run(&notifier, 1).await;
        assert_eq!(notifier.to(fx.user).len(), 1);
        // A programme subscribed to later that day still gets its notice,
        // and a second message; a third waits, unless it closes tomorrow.
        fx.due_in(7, "마 지원").await;
        fx.run(&notifier, 2).await;
        assert_eq!(notifier.to(fx.user).len(), 2);
        fx.due_in(7, "바 지원").await;
        fx.run(&notifier, 3).await;
        assert_eq!(notifier.to(fx.user).len(), 2);
        assert_eq!(fx.states().await.len(), 6);
        fx.due_in(1, "사 지원").await;
        fx.run(&notifier, 4).await;
        let sent = notifier.to(fx.user);
        assert_eq!(sent.len(), 3);
        assert!(sent[2]
            .body
            .contains("내일 마감 '사 지원', 7일 후 마감 '바 지원'"));
        fx.finish().await;
    }

    /// Audit A4: a push no provider took is tried again every hour of the
    /// day's window, and never once it may have arrived.
    #[tokio::test]
    async fn only_an_untaken_push_is_retried_and_only_in_the_daytime() {
        let _guard = DATABASE.lock().await;
        let mut fx = Fixture::new().await;
        fx.due_in(3, "재시도 지원").await;
        let notifier = FakeNotifier::answering(&[Delivery::NotAccepted, Delivery::Accepted]);
        assert_eq!(fx.run(&notifier, 0).await.retrying, 1);
        assert_eq!(fx.states().await, [("pending".to_string(), 1)]);
        // 21:00 KST and 08:00 KST: nothing leaves.
        fx.run(&notifier, 12).await;
        fx.run(&notifier, -1).await;
        assert_eq!(notifier.to(fx.user).len(), 1);
        assert_eq!(fx.run(&notifier, 1).await.sent, 1);
        fx.run(&notifier, 2).await;
        assert_eq!(notifier.to(fx.user).len(), 2);
        assert_eq!(fx.states().await, [("sent".to_string(), 2)]);
        fx.finish().await;

        let mut fx = Fixture::new().await;
        fx.due_in(3, "거절 지원").await;
        let notifier = FakeNotifier::answering(&[Delivery::NotAccepted]);
        for hour in 0..14 {
            fx.run(&notifier, hour).await;
        }
        let sent = notifier.to(fx.user);
        assert_eq!(sent.len(), 12, "09:00 to 20:00");
        // Never valid past the Korean day whose count it states.
        assert_eq!(sent[0].ttl_secs, 15 * 3600);
        assert_eq!(sent[11].ttl_secs, 4 * 3600);
        assert!(sent.iter().all(|p| p.message_id.is_some()));
        assert_eq!(fx.states().await, [("failed".to_string(), 12)]);
        fx.finish().await;

        let mut fx = Fixture::new().await;
        fx.due_in(3, "미확인 지원").await;
        let notifier = FakeNotifier::answering(&[Delivery::Failed]);
        assert_eq!(fx.run(&notifier, 0).await.gave_up, 1);
        fx.run(&notifier, 1).await;
        assert_eq!(notifier.to(fx.user).len(), 1);
        fx.finish().await;
    }

    /// Push audit P9: "7일 후 마감! … 지원하지 않으면" came while nobody
    /// could apply yet.
    #[tokio::test]
    async fn no_alert_before_applications_open() {
        let _guard = DATABASE.lock().await;
        let mut fx = Fixture::new().await;
        let id = fx.due_in(3, "아직 안 열린 지원").await;
        let opens = |minutes: i32| {
            sqlx::query("UPDATE programs SET application_start_at=now()+make_interval(mins => $2) WHERE id=$1")
                .bind(id)
                .bind(minutes)
                .execute(&fx.pool)
        };
        let notifier = FakeNotifier::answering(&[Delivery::Accepted]);
        opens(1440).await.unwrap();
        fx.run(&notifier, 0).await;
        assert!(notifier.to(fx.user).is_empty());
        opens(-1).await.unwrap();
        fx.run(&notifier, 1).await;
        assert_eq!(notifier.to(fx.user).len(), 1);
        fx.finish().await;
    }

    /// Push audit P3, end to end: accepted by Expo, refused by Apple, sent
    /// again in the next hour of the same day.
    #[tokio::test]
    async fn an_alert_refused_in_its_receipt_is_sent_again_the_same_day() {
        let _guard = DATABASE.lock().await;
        let mut fx = Fixture::new().await;
        fx.due_in(1, "영수증 거절 지원").await;
        let notifier = FakeNotifier::answering(&[Delivery::Accepted]);
        fx.run(&notifier, 0).await;
        let message = notifier.to(fx.user)[0].message_id.unwrap();
        sqlx::query("INSERT INTO expo_push_tickets(ticket_id,user_id,expo_token,message_id,status,error_detail) VALUES($1,$2,'t',$3,'error','InvalidCredentials')")
            .bind(Uuid::new_v4().to_string())
            .bind(fx.user)
            .bind(message)
            .execute(&fx.pool)
            .await
            .unwrap();
        correct_refused(&fx.pool).await.unwrap();
        assert_eq!(fx.states().await, [("pending".to_string(), 1)]);
        assert_eq!(fx.run(&notifier, 1).await.sent, 1);
        assert_eq!(fx.states().await, [("sent".to_string(), 2)]);
        // The first message's receipts say nothing about the second.
        correct_refused(&fx.pool).await.unwrap();
        assert_eq!(fx.states().await, [("sent".to_string(), 2)]);
        fx.finish().await;
    }

    /// Turning the alert, the deadline notices or the push channel off after
    /// a refused attempt withdraws it; one still wanted is given up.
    #[tokio::test]
    async fn an_alert_turned_off_after_a_refusal_is_not_a_failure() {
        let _guard = DATABASE.lock().await;
        for (sql, state, gave_up) in [
            (
                "UPDATE alert_subscriptions SET enabled=false WHERE user_id=$1",
                "withdrawn",
                0,
            ),
            (
                "DELETE FROM alert_subscriptions WHERE user_id=$1",
                "withdrawn",
                0,
            ),
            (
                "INSERT INTO notification_preferences(user_id,notify_deadline) VALUES($1,false)",
                "withdrawn",
                0,
            ),
            (
                "INSERT INTO notification_preferences(user_id,channel_push) VALUES($1,false)",
                "withdrawn",
                0,
            ),
            ("SELECT $1::uuid", "failed", 1),
        ] {
            let mut fx = Fixture::new().await;
            fx.due_in(3, "거절 뒤 해지").await;
            let notifier = FakeNotifier::answering(&[Delivery::NotAccepted]);
            assert_eq!(fx.run(&notifier, 0).await.retrying, 1);
            sqlx::query(sql)
                .bind(fx.user)
                .execute(&fx.pool)
                .await
                .unwrap();
            let run = fx.run(&notifier, 24).await;
            let states = fx.states().await;
            fx.finish().await;
            assert_eq!(run.gave_up, gave_up, "{sql}");
            assert_eq!(states, [(state.to_string(), 1)], "{sql}");
        }
    }

    /// Between a refusal and the retry the user may apply, or a worker may
    /// stop with the outcome unrecorded. Neither sends again.
    #[tokio::test]
    async fn a_retry_reads_the_users_state_again() {
        let _guard = DATABASE.lock().await;
        let mut fx = Fixture::new().await;
        let applied = fx.due_in(3, "신청한 지원").await;
        let notifier = FakeNotifier::answering(&[Delivery::NotAccepted, Delivery::Accepted]);
        fx.run(&notifier, 0).await;
        sqlx::query(
            "INSERT INTO user_program_states(user_id,program_id,state) VALUES($1,$2,'applied')",
        )
        .bind(fx.user)
        .bind(applied)
        .execute(&fx.pool)
        .await
        .unwrap();
        fx.run(&notifier, 1).await;
        assert_eq!(notifier.to(fx.user).len(), 1);
        // The next day the unsent alert is closed. Nothing was given up.
        assert_eq!(fx.run(&notifier, 24).await.gave_up, 0);
        assert_eq!(fx.states().await, [("withdrawn".to_string(), 1)]);
        sqlx::query("DELETE FROM alert_deliveries WHERE user_id=$1")
            .bind(fx.user)
            .execute(&fx.pool)
            .await
            .unwrap();

        fx.due_in(3, "중단된 지원").await;
        fx.run(&notifier, 0).await;
        assert_eq!(notifier.to(fx.user).len(), 2);
        sqlx::query("UPDATE alert_deliveries SET push_state='sending' WHERE user_id=$1 AND push_state='sent'")
            .bind(fx.user)
            .execute(&fx.pool)
            .await
            .unwrap();
        fx.run(&notifier, 1).await;
        assert_eq!(notifier.to(fx.user).len(), 2);
        assert!(fx.states().await.iter().all(|(state, _)| state == "failed"));
        // A row an earlier worker wrote has no state and is never sent.
        sqlx::query("UPDATE alert_deliveries SET push_state=NULL WHERE user_id=$1")
            .bind(fx.user)
            .execute(&fx.pool)
            .await
            .unwrap();
        fx.run(&notifier, 2).await;
        assert_eq!(notifier.to(fx.user).len(), 2);
        fx.finish().await;
    }

    #[test]
    fn a_grouped_message_keeps_the_copy_and_one_kakao_template_per_day() {
        let candidate = |title: &str| AlertCandidate {
            user_id: Uuid::nil(),
            program_id: Uuid::new_v4(),
            phone: Some("01000000000".into()),
            in_app_visible: true,
            expo_tokens: vec!["ExpoPushToken[fixture]".into()],
            title: title.into(),
            benefit_amount_monthly: Some(300_000),
            effective_deadline: Some("2026-12-31T14:59:59Z".parse().unwrap()),
        };
        let one = payloads(&[(7, candidate("가"))]);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].body, build_payload(&candidate("가"), 7).body);
        let same_day = payloads(&[(7, candidate("가")), (7, candidate("나"))]);
        assert_eq!(same_day[0].title, "마지미 마감 알림 (7일 후)");
        assert_eq!(
            same_day[0].body,
            "7일 후 마감! '가' 외 1건에 지원하지 않으면 혜택을 놓칠 수 있어요."
        );
        assert_eq!(same_day[0].phone, None);
        assert_eq!(same_day.len(), 2);
        assert!(same_day[1].expo_tokens.is_empty());
        assert_eq!(same_day[1].template_code, "DEADLINE_D7");
        assert_eq!(same_day[1].template_vars["#{프로그램명}"], "가 외 1건");
        assert!(!same_day[1].template_vars.contains_key("#{혜택금액}"));
        let mixed = payloads(&[(1, candidate("가")), (3, candidate("나"))]);
        assert_eq!(
            mixed[0].body,
            "내일 마감 '가', 3일 후 마감 '나'에 지원하지 않으면 혜택을 놓칠 수 있어요."
        );
        let codes: Vec<&str> = mixed[1..]
            .iter()
            .map(|p| p.template_code.as_str())
            .collect();
        assert_eq!(codes, ["DEADLINE_D1", "DEADLINE_D3"]);
    }
}
