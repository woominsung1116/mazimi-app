//! 알림 발송 인프라.
//!
//! ## 채널
//! - **카카오 알림톡** (`kakao`): 템플릿 기반 문자 알림. `KAKAO_BIZ_API_KEY` 등 env 필요.
//! - **Expo Push** (`expo_push`): Expo Push Notifications API. API 키 불필요.
//!
//! ## 동작 원칙
//! - env 키가 없는 채널은 warn 후 skip (panic 없음)
//! - 채널별 발송 실패는 warn 후 나머지 채널 계속 시도
//! - 수신 정보(phone/expo_token)가 없는 유저는 debug 로그만 남김
//! - Expo 티켓은 DB(expo_push_tickets)에 저장하여 워커 재시작 후에도 영수증 조회 가능

use anyhow::Result;
use sqlx::PgPool;
use std::collections::HashMap;
use uuid::Uuid;

pub mod expo_push;
pub mod kakao;

/// 알림 발송에 필요한 공통 페이로드.
#[derive(Debug, Clone)]
pub struct NotificationPayload {
    pub user_id: Uuid,

    /// 카카오 알림톡 수신자 전화번호 (하이픈 없는 11자리, 예: 01012345678)
    pub phone: Option<String>,

    /// Expo push 토큰 (형식: ExponentPushToken[xxx])
    pub expo_tokens: Vec<String>,

    /// What the push is, for the app's tap routing (`data.type`)
    pub kind: &'static str,

    /// 관련 프로그램 UUID (딥링크용)
    pub program_id: Option<Uuid>,

    /// The assistant conversation a tap opens
    pub conversation_id: Option<Uuid>,

    /// `alert_deliveries.push_message_id`: the alerts a refusing receipt
    /// corrects. `None` where another channel may have delivered them.
    pub message_id: Option<Uuid>,

    /// How long a phone that is off may still receive the push
    pub ttl_secs: u64,

    /// 카카오 알림톡 템플릿 코드 (비즈니스 포털에 등록된 코드)
    pub template_code: String,

    /// 알림 제목
    pub title: String,

    /// 알림 본문 (카카오는 template_vars로 치환)
    pub body: String,

    /// 카카오 템플릿 변수 치환 맵
    /// 예: `{"#{프로그램명}" => "청년 장학금", "#{마감일}" => "2026-03-27"}`
    pub template_vars: HashMap<String, String>,
}

/// What became of one message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// A channel accepted it for at least one receiver.
    Accepted,
    /// The user has no receiver on an active channel.
    NoChannel,
    /// No channel took it, so sending it again duplicates nothing.
    NotAccepted,
    /// Refused for good, or sent with no answer: it may have arrived, so it
    /// is not sent again.
    Failed,
}

/// Where a message goes. The worker's is [`NotificationDispatcher`].
pub trait Notifier: Send + Sync {
    fn deliver(
        &self,
        payload: &NotificationPayload,
    ) -> impl std::future::Future<Output = Delivery> + Send;
}

/// The provider certainly did not take the message: the connection was never
/// made, or it answered 429 or 503. Any other 5xx may come from a gateway
/// after the provider took the message.
#[derive(Debug)]
struct NotTaken(String);

impl std::fmt::Display for NotTaken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotTaken {}

/// What one receipt check found, in tickets.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReceiptSummary {
    pub checked: usize,
    pub ok: usize,
    /// The app is gone from the device; its registration was removed.
    pub device_gone: usize,
    /// Apple or Google refused our push credential: no push arrives until it
    /// is corrected at Expo.
    pub credential_errors: usize,
    pub other_errors: usize,
}

/// A failed request as [`NotTaken`] when no connection was made.
fn request_error(provider: &str, error: reqwest::Error) -> anyhow::Error {
    let connect = error.is_connect();
    let message = format!("{provider} HTTP request failed: {}", error.without_url());
    if connect {
        NotTaken(message).into()
    } else {
        anyhow::anyhow!(message)
    }
}

/// An error status as [`NotTaken`] when it says the message was refused.
fn status_error(provider: &str, status: reqwest::StatusCode) -> anyhow::Error {
    let message = format!("{provider} HTTP error: status={status}");
    if matches!(
        status,
        reqwest::StatusCode::TOO_MANY_REQUESTS | reqwest::StatusCode::SERVICE_UNAVAILABLE
    ) {
        NotTaken(message).into()
    } else {
        anyhow::anyhow!(message)
    }
}

fn failure(error: &anyhow::Error) -> Delivery {
    if error.downcast_ref::<NotTaken>().is_some() {
        Delivery::NotAccepted
    } else {
        Delivery::Failed
    }
}

/// One outcome for several receivers. Anything accepted ends it (a second
/// send would reach that receiver twice); anything unconfirmed forbids a
/// retry; otherwise a retry is safe.
pub fn combine(outcomes: &[Delivery]) -> Delivery {
    for outcome in [Delivery::Accepted, Delivery::Failed, Delivery::NotAccepted] {
        if outcomes.contains(&outcome) {
            return outcome;
        }
    }
    Delivery::NoChannel
}

/// Read provider responses with a decompressed size bound. Raw response bodies
/// may reflect recipient data and must never be included in errors or logs.
async fn read_provider_response(mut response: reqwest::Response, provider: &str) -> Result<String> {
    const MAX_BYTES: usize = 1024 * 1024;
    anyhow::ensure!(
        response.content_length().unwrap_or(0) <= MAX_BYTES as u64,
        "{provider}: response too large"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| anyhow::anyhow!("{provider}: response read failed: {}", e.without_url()))?
    {
        anyhow::ensure!(
            body.len().saturating_add(chunk.len()) <= MAX_BYTES,
            "{provider}: response too large"
        );
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| anyhow::anyhow!("{provider}: response is not UTF-8"))
}

/// pending 티켓 조회용 내부 구조체.
#[derive(sqlx::FromRow)]
struct PendingTicketRow {
    ticket_id: String,
    expo_token: String,
}

/// 카카오 알림톡 + Expo Push 두 채널에 순차 발송하는 디스패처.
///
/// `from_env(pool)`로 생성하면 가용 채널만 활성화하며,
/// 키가 없는 채널은 서버 시작 시 한 번만 warn 로그를 남긴다.
///
/// Expo 전송 시 받은 티켓 ID는 DB(`expo_push_tickets`)에 저장되며,
/// `check_pending_receipts()`로 Expo 영수증 API를 통해 전달 결과를 확인한다.
/// DB 저장 방식이므로 워커 재시작 후에도 티켓이 유실되지 않는다.
pub struct NotificationDispatcher {
    kakao: Option<kakao::KakaoClient>,
    expo: Option<expo_push::ExpoPushClient>,
    pool: PgPool,
}

impl NotificationDispatcher {
    /// 환경변수를 읽어 가용한 채널을 초기화한다.
    /// 개별 채널 초기화 실패는 panic 없이 해당 채널만 비활성화한다.
    pub fn from_env(pool: PgPool) -> Self {
        let kakao = match kakao::KakaoClient::from_env() {
            Ok(c) => {
                tracing::info!("kakao alimtalk notifier initialized");
                Some(c)
            }
            Err(e) => {
                tracing::warn!(error = %e, "kakao alimtalk disabled (env not set)");
                None
            }
        };

        let expo = match expo_push::ExpoPushClient::new() {
            Ok(c) => {
                tracing::info!("expo push notifier initialized");
                Some(c)
            }
            Err(e) => {
                tracing::warn!(error = %e, "expo push disabled (client init failed)");
                None
            }
        };

        Self { kakao, expo, pool }
    }

    /// 가용한 모든 채널에 발송을 시도하고 결과를 하나로 합친다 ([`combine`]).
    ///
    /// - 채널별 실패 → warn 로그 후 계속
    /// - 수신 정보 없음 → debug 로그만
    /// - Expo 전송 성공 시 티켓 ID를 DB에 INSERT한다.
    async fn send(&self, payload: &NotificationPayload) -> Delivery {
        let mut outcomes = Vec::new();

        // ── 카카오 알림톡 ──
        if let (Some(kakao), Some(_)) = (&self.kakao, &payload.phone) {
            match kakao.send(payload).await {
                Ok(()) => {
                    outcomes.push(Delivery::Accepted);
                    tracing::info!(
                        user_id = %payload.user_id,
                        template_code = %payload.template_code,
                        "kakao alimtalk sent"
                    );
                }
                Err(e) => {
                    outcomes.push(failure(&e));
                    tracing::warn!(
                        user_id = %payload.user_id,
                        error = %e,
                        "kakao alimtalk send failed, continuing"
                    );
                }
            }
        }

        // ── Expo Push ── one batched request per user (Expo accepts up to 100
        // messages per call and returns tickets in input order).
        if let Some(expo) = &self.expo {
            if !payload.expo_tokens.is_empty() {
                let messages: Vec<_> = payload
                    .expo_tokens
                    .iter()
                    .map(|token| expo_push::ExpoPushMessage::new(token.clone(), payload))
                    .collect();
                match expo.send_batch(&messages).await {
                    Ok(tickets) => {
                        if tickets.len() != messages.len() {
                            // Which device is missing is not known.
                            outcomes.push(Delivery::Failed);
                            tracing::warn!(
                                user_id = %payload.user_id,
                                sent = messages.len(),
                                tickets = tickets.len(),
                                "expo returned a different number of tickets than messages"
                            );
                        }
                        outcomes.extend(tickets.iter().map(expo_push::ExpoPushTicket::delivery));
                        self.record_expo_tickets(payload, tickets).await;
                    }
                    Err(e) => {
                        outcomes.push(failure(&e));
                        tracing::warn!(
                            user_id = %payload.user_id,
                            error   = %e,
                            "expo push batch send failed, continuing"
                        );
                    }
                }
            }
        }

        if outcomes.is_empty() {
            tracing::debug!(
                user_id    = %payload.user_id,
                has_phone  = payload.phone.is_some(),
                has_token  = !payload.expo_tokens.is_empty(),
                kakao_on   = self.kakao.is_some(),
                expo_on    = self.expo.is_some(),
                "no active notification channel for this user"
            );
        }

        combine(&outcomes)
    }

    /// Records the tickets of one message. A device that may have received it
    /// without a ticket on record (not saved, no id, no ticket at all) would
    /// get it twice if another device's refusal sent it again, so the
    /// message's tickets then correct no alert.
    async fn record_expo_tickets(
        &self,
        payload: &NotificationPayload,
        tickets: Vec<expo_push::ExpoPushTicket>,
    ) {
        let mut complete = tickets.len() == payload.expo_tokens.len();
        for (token, ticket) in payload.expo_tokens.iter().zip(tickets) {
            complete &= self.record_expo_ticket(payload, token, ticket).await;
        }
        if complete || payload.message_id.is_none() {
            return;
        }
        if let Err(error) =
            sqlx::query("UPDATE expo_push_tickets SET message_id=NULL WHERE message_id=$1")
                .bind(payload.message_id)
                .execute(&self.pool)
                .await
        {
            tracing::warn!(%error, "failed to detach the tickets of a partly recorded message");
        }
    }

    /// 티켓 1건을 처리한다: 성공 티켓은 영수증 조회용으로 저장하고,
    /// `DeviceNotRegistered`는 해당 토큰을 즉시 폐기한다. False when Expo took
    /// the push and its ticket is not on record.
    async fn record_expo_ticket(
        &self,
        payload: &NotificationPayload,
        token: &str,
        ticket: expo_push::ExpoPushTicket,
    ) -> bool {
        if ticket.status == "ok" {
            tracing::info!(
                user_id   = %payload.user_id,
                ticket_id = %ticket.id,
                "expo push sent"
            );
            if ticket.id.is_empty() {
                return false;
            }
            let saved = sqlx::query(
                r#"
                INSERT INTO expo_push_tickets (ticket_id, user_id, expo_token, message_id)
                VALUES ($1, $2, $3, $4)
                ON CONFLICT (ticket_id) DO NOTHING
                "#,
            )
            .bind(&ticket.id)
            .bind(payload.user_id)
            .bind(token)
            .bind(payload.message_id)
            .execute(&self.pool)
            .await;
            return match saved {
                Ok(saved) => saved.rows_affected() == 1,
                Err(e) => {
                    tracing::warn!(
                        ticket_id = %ticket.id,
                        error = %e,
                        "failed to persist expo ticket to DB"
                    );
                    false
                }
            };
        }
        tracing::warn!(
            user_id = %payload.user_id,
            error_code = ticket.error_code(),
            "expo push ticket error"
        );
        if ticket.error_code() == "DeviceNotRegistered" {
            if let Err(error) = sqlx::query("DELETE FROM push_tokens WHERE user_id=$1 AND token=$2")
                .bind(payload.user_id)
                .bind(token)
                .execute(&self.pool)
                .await
            {
                tracing::warn!(error=%error,"failed to retire unregistered push device");
            }
        }
        true
    }

    /// DB에서 pending 상태 티켓을 조회하여 Expo 영수증 API로 전달 상태를 확인한다.
    ///
    /// - 성공(ok): status → 'ok', checked_at 기록
    /// - 오류: status → 'error' 또는 'device_not_registered', error_detail 기록
    /// - `DeviceNotRegistered`: push_tokens 테이블에서 해당 토큰 삭제
    /// - API 호출 실패: 행을 그대로 두어 다음 폴링 주기에 재시도
    /// - A deadline message no device received is corrected in
    ///   `alert_deliveries` and, when a retry can help, sent again
    ///   ([`crate::alerts::correct_refused`])
    pub async fn check_pending_receipts(&self) -> ReceiptSummary {
        let summary = self.read_receipts().await;
        if let Err(error) = crate::alerts::correct_refused(&self.pool).await {
            tracing::warn!(%error, "failed to correct refused deadline alerts");
        }
        summary
    }

    async fn read_receipts(&self) -> ReceiptSummary {
        let Some(expo) = &self.expo else {
            tracing::debug!("expo receipt check: expo client not active, skipping");
            return ReceiptSummary::default();
        };

        // A missing receipt must not occupy the oldest 1,000 slots forever.
        // Mark it unconfirmed; do not resend and risk a duplicate notification.
        if let Err(error) = sqlx::query("UPDATE expo_push_tickets SET status='error', checked_at=now(), error_detail='ReceiptUnavailable' WHERE status='pending' AND created_at<now()-interval '48 hours'")
            .execute(&self.pool).await {
            tracing::warn!(error=%error, "failed to retire stale push receipts");
            return ReceiptSummary::default();
        }

        // pending 티켓 조회
        let rows: Vec<PendingTicketRow> = match sqlx::query_as(
            "SELECT ticket_id, expo_token FROM expo_push_tickets WHERE status = 'pending' ORDER BY created_at ASC LIMIT 1000",
        )
        .fetch_all(&self.pool)
        .await
        {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, "expo receipt check: failed to fetch pending tickets");
                return ReceiptSummary::default();
            }
        };

        if rows.is_empty() {
            tracing::debug!("expo receipt check: no pending tickets");
            return ReceiptSummary::default();
        }

        // ticket_id → expo_token 맵 구성
        let token_map: HashMap<String, String> = rows
            .into_iter()
            .map(|r| (r.ticket_id, r.expo_token))
            .collect();

        let ids: Vec<String> = token_map.keys().cloned().collect();
        tracing::info!(count = ids.len(), "expo receipt check: checking tickets");

        let results = match expo.check_receipts(&ids).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "expo receipt check failed; leaving tickets pending for retry"
                );
                return ReceiptSummary::default();
            }
        };

        let summary = record_receipts(&self.pool, &token_map, &results).await;
        tracing::info!(?summary, "expo receipt check complete");
        summary
    }

    /// 활성화된 채널이 하나라도 있으면 true.
    #[allow(dead_code)]
    pub fn has_any_channel(&self) -> bool {
        self.kakao.is_some() || self.expo.is_some()
    }
}

/// Stores what the receipts say and removes devices that are gone.
async fn record_receipts(
    pool: &PgPool,
    tokens: &HashMap<String, String>,
    results: &[expo_push::ReceiptResult],
) -> ReceiptSummary {
    let mut summary = ReceiptSummary {
        checked: results.len(),
        ..ReceiptSummary::default()
    };
    for result in results {
        let ok = result.status == "ok";
        let gone = !ok && result.is_device_not_registered();
        let status = if ok {
            summary.ok += 1;
            "ok"
        } else if gone {
            summary.device_gone += 1;
            "device_not_registered"
        } else {
            if result.is_credential_error() {
                summary.credential_errors += 1;
            } else {
                summary.other_errors += 1;
            }
            "error"
        };
        if let Err(error) = sqlx::query(
            "UPDATE expo_push_tickets SET status = $2, checked_at = NOW(), error_detail = $3 \
             WHERE ticket_id = $1",
        )
        .bind(&result.ticket_id)
        .bind(status)
        .bind((!ok).then(|| result.error_detail_str()).flatten())
        .execute(pool)
        .await
        {
            tracing::warn!(ticket_id = %result.ticket_id, %error, "failed to store a push receipt");
        }
        // 유효하지 않은 토큰 삭제
        if let Some(token) = tokens.get(&result.ticket_id).filter(|_| gone) {
            if let Err(error) = sqlx::query("DELETE FROM push_tokens WHERE token = $1")
                .bind(token)
                .execute(pool)
                .await
            {
                tracing::warn!(ticket_id = %result.ticket_id, %error, "failed to delete stale push token");
            }
        }
    }
    summary
}

impl Notifier for NotificationDispatcher {
    async fn deliver(&self, payload: &NotificationPayload) -> Delivery {
        self.send(payload).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn payload(user_id: Uuid) -> NotificationPayload {
        NotificationPayload {
            user_id,
            phone: None,
            expo_tokens: Vec::new(),
            kind: "program_deadline",
            program_id: None,
            conversation_id: None,
            message_id: None,
            ttl_secs: 86_400,
            template_code: String::new(),
            title: "제목".into(),
            body: "본문".into(),
            template_vars: HashMap::new(),
        }
    }

    fn receipt(ticket: &str, error: Option<&str>) -> expo_push::ReceiptResult {
        expo_push::ReceiptResult {
            ticket_id: ticket.into(),
            status: if error.is_some() { "error" } else { "ok" }.into(),
            error_message: None,
            details: error.map(|error| serde_json::json!({ "error": error })),
        }
    }

    /// Push audit P3: Apple refused every push of a day and all six alerts
    /// stayed "sent". A receipt now corrects the alert it belongs to.
    #[tokio::test]
    async fn a_refusing_receipt_corrects_the_alert() {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .expect("isolated test database is required");
        let user = Uuid::new_v4();
        sqlx::query("INSERT INTO users(id) VALUES($1)")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        let credential = Some("InvalidCredentials");
        // Receipts of the devices of one message; an outer None = no receipt yet.
        type Device = Option<Option<&'static str>>;
        let cases: [(&[Device], i16, &str); 9] = [
            (&[Some(None)], 1, "sent"),
            (&[Some(credential)], 1, "pending"),
            (&[Some(Some("MessageRateExceeded"))], 1, "pending"),
            (
                &[Some(credential)],
                crate::alerts::MAX_PUSH_ATTEMPTS,
                "failed",
            ),
            // One device has it, or may still get it.
            (&[Some(credential), Some(None)], 1, "sent"),
            (&[Some(credential), None], 1, "sent"),
            (
                &[Some(credential), Some(Some("DeviceNotRegistered"))],
                1,
                "pending",
            ),
            (&[Some(Some("DeviceNotRegistered"))], 1, "no_channel"),
            (&[Some(Some("MessageTooBig"))], 1, "failed"),
        ];
        let mut programs = Vec::new();
        for (devices, attempts, expected) in cases {
            let (program, message) = (Uuid::new_v4(), Uuid::new_v4());
            programs.push(program);
            sqlx::query("INSERT INTO programs(id,program_type,source_type,title) VALUES($1,'welfare','manual','영수증 검증')")
                .bind(program).execute(&pool).await.unwrap();
            sqlx::query("INSERT INTO alert_deliveries(id,user_id,program_id,alert_type,alert_date,push_state,push_attempts,push_message_id) VALUES(gen_random_uuid(),$1,$2,'d3',current_date,'sent',$3,$4)")
                .bind(user).bind(program).bind(attempts).bind(message).execute(&pool).await.unwrap();
            let mut tokens = HashMap::new();
            let mut receipts = Vec::new();
            for device in devices {
                let ticket = Uuid::new_v4().to_string();
                let token = format!("ExpoPushToken[{}]", Uuid::new_v4().simple());
                sqlx::query("INSERT INTO push_tokens(user_id,token,platform) VALUES($1,$2,'ios')")
                    .bind(user)
                    .bind(&token)
                    .execute(&pool)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO expo_push_tickets(ticket_id,user_id,expo_token,message_id) VALUES($1,$2,$3,$4)")
                    .bind(&ticket).bind(user).bind(&token).bind(message).execute(&pool).await.unwrap();
                if let Some(error) = device {
                    receipts.push(receipt(&ticket, *error));
                    tokens.insert(ticket, token);
                }
            }
            let summary = record_receipts(&pool, &tokens, &receipts).await;
            crate::alerts::correct_refused(&pool).await.unwrap();
            assert_eq!(summary.checked, receipts.len());
            assert_eq!(
                summary.credential_errors,
                devices.iter().filter(|d| **d == Some(credential)).count()
            );
            let state: String = sqlx::query_scalar(
                "SELECT push_state FROM alert_deliveries WHERE user_id=$1 AND program_id=$2",
            )
            .bind(user)
            .bind(program)
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(state, expected, "{devices:?} after {attempts} tries");
            let left: i64 =
                sqlx::query_scalar("SELECT count(*) FROM push_tokens WHERE token = ANY($1)")
                    .bind(tokens.values().cloned().collect::<Vec<_>>())
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(left as usize, tokens.len() - summary.device_gone);
        }
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id=ANY($1)")
            .bind(programs)
            .execute(&pool)
            .await
            .unwrap();
    }

    /// Inspection F4 and F5. A stop between storing the receipts and
    /// correcting the alert is made up for at the next check, with no ticket
    /// pending any more; and a refusal never sends again what a device whose
    /// ticket is not on record may have received.
    #[tokio::test]
    async fn only_a_fully_recorded_message_is_corrected_and_at_any_later_check() {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = PgPool::connect(&url)
            .await
            .expect("isolated test database is required");
        // No Expo client: nothing can be sent or asked.
        let dispatcher = NotificationDispatcher {
            kakao: None,
            expo: None,
            pool: pool.clone(),
        };
        let (user, program) = (Uuid::new_v4(), Uuid::new_v4());
        sqlx::query("INSERT INTO users(id) VALUES($1)")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO programs(id,program_type,source_type,title) VALUES($1,'welfare','manual','영수증 누락 검증')")
            .bind(program).execute(&pool).await.unwrap();
        let ticket = |status: &str, id: String, error: Option<&str>| expo_push::ExpoPushTicket {
            status: status.into(),
            id,
            details: error.map(|error| serde_json::json!({ "error": error })),
        };
        let good = || ticket("ok", Uuid::new_v4().to_string(), None);
        let mut states = Vec::new();
        // Tickets of a message to two devices; the first is always refused.
        for (case, second) in [
            ("both on record", Some(good())),
            (
                "refused at once",
                Some(ticket("error", String::new(), Some("InvalidCredentials"))),
            ),
            // Postgres stores no NUL, so this insert fails.
            (
                "not saved",
                Some(ticket("ok", format!("{}\0", Uuid::new_v4()), None)),
            ),
            ("without an id", Some(ticket("ok", String::new(), None))),
            ("missing", None),
        ] {
            let message = Uuid::new_v4();
            sqlx::query("DELETE FROM alert_deliveries WHERE user_id=$1")
                .bind(user)
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO alert_deliveries(id,user_id,program_id,alert_type,alert_date,push_state,push_attempts,push_message_id) VALUES(gen_random_uuid(),$1,$2,'d3',current_date,'sent',1,$3)")
                .bind(user).bind(program).bind(message).execute(&pool).await.unwrap();
            let sent = NotificationPayload {
                expo_tokens: vec![format!("a-{message}"), format!("b-{message}")],
                message_id: Some(message),
                ..payload(user)
            };
            let tickets = std::iter::once(good()).chain(second).collect();
            dispatcher.record_expo_tickets(&sent, tickets).await;
            // Every receipt on record is a refusal, and the worker stopped there.
            sqlx::query("UPDATE expo_push_tickets SET status='error',error_detail='InvalidCredentials' WHERE user_id=$1")
                .bind(user).execute(&pool).await.unwrap();
            dispatcher.check_pending_receipts().await;
            let state: String =
                sqlx::query_scalar("SELECT push_state FROM alert_deliveries WHERE user_id=$1")
                    .bind(user)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            states.push((case, state));
        }
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id=$1")
            .bind(program)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            states,
            [
                ("both on record", "pending".to_string()),
                ("refused at once", "pending".to_string()),
                ("not saved", "sent".to_string()),
                ("without an id", "sent".to_string()),
                ("missing", "sent".to_string()),
            ]
        );
    }

    #[test]
    fn only_a_message_no_provider_took_is_sent_again() {
        use reqwest::StatusCode;
        for (status, outcome) in [
            (StatusCode::TOO_MANY_REQUESTS, Delivery::NotAccepted),
            (StatusCode::SERVICE_UNAVAILABLE, Delivery::NotAccepted),
            (StatusCode::BAD_REQUEST, Delivery::Failed),
            (StatusCode::INTERNAL_SERVER_ERROR, Delivery::Failed),
            (StatusCode::BAD_GATEWAY, Delivery::Failed),
            (StatusCode::GATEWAY_TIMEOUT, Delivery::Failed),
        ] {
            assert_eq!(failure(&status_error("expo push", status)), outcome);
        }
        // An answer that cannot be read may follow a delivered message.
        assert_eq!(
            failure(&anyhow::anyhow!("response parse failed")),
            Delivery::Failed
        );
        use Delivery::{Accepted, Failed, NoChannel, NotAccepted};
        assert_eq!(combine(&[]), NoChannel);
        assert_eq!(combine(&[NoChannel, NotAccepted]), NotAccepted);
        assert_eq!(combine(&[NotAccepted, Accepted, Failed]), Accepted);
        assert_eq!(combine(&[NotAccepted, Failed]), Failed);
    }
}
