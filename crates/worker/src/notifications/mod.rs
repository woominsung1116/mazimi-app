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

    /// 관련 프로그램 UUID (딥링크용)
    pub program_id: Option<Uuid>,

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
                    .map(|token| {
                        expo_push::ExpoPushMessage::deadline_alert(
                            token.clone(),
                            payload.title.clone(),
                            payload.body.clone(),
                            payload.program_id,
                        )
                    })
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
                        for (token, ticket) in payload.expo_tokens.iter().zip(tickets) {
                            outcomes.push(ticket.delivery());
                            self.record_expo_ticket(payload, token, ticket).await;
                        }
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

    /// 티켓 1건을 처리한다: 성공 티켓은 영수증 조회용으로 저장하고,
    /// `DeviceNotRegistered`는 해당 토큰을 즉시 폐기한다.
    async fn record_expo_ticket(
        &self,
        payload: &NotificationPayload,
        token: &str,
        ticket: expo_push::ExpoPushTicket,
    ) {
        if ticket.status == "ok" {
            tracing::info!(
                user_id   = %payload.user_id,
                ticket_id = %ticket.id,
                "expo push sent"
            );
            if ticket.id.is_empty() {
                return;
            }
            if let Err(e) = sqlx::query(
                r#"
                INSERT INTO expo_push_tickets (ticket_id, user_id, expo_token)
                VALUES ($1, $2, $3)
                ON CONFLICT (ticket_id) DO NOTHING
                "#,
            )
            .bind(&ticket.id)
            .bind(payload.user_id)
            .bind(token)
            .execute(&self.pool)
            .await
            {
                tracing::warn!(
                    ticket_id = %ticket.id,
                    error = %e,
                    "failed to persist expo ticket to DB"
                );
            }
            return;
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
    }

    /// DB에서 pending 상태 티켓을 조회하여 Expo 영수증 API로 전달 상태를 확인한다.
    ///
    /// - 성공(ok): status → 'ok', checked_at 기록
    /// - 오류: status → 'error' 또는 'device_not_registered', error_detail 기록
    /// - `DeviceNotRegistered`: push_tokens 테이블에서 해당 토큰 삭제
    /// - API 호출 실패: 행을 그대로 두어 다음 폴링 주기에 재시도
    pub async fn check_pending_receipts(&self) {
        let Some(expo) = &self.expo else {
            tracing::debug!("expo receipt check: expo client not active, skipping");
            return;
        };

        // A missing receipt must not occupy the oldest 1,000 slots forever.
        // Mark it unconfirmed; do not resend and risk a duplicate notification.
        if let Err(error) = sqlx::query("UPDATE expo_push_tickets SET status='error', checked_at=now(), error_detail='ReceiptUnavailable' WHERE status='pending' AND created_at<now()-interval '48 hours'")
            .execute(&self.pool).await {
            tracing::warn!(error=%error, "failed to retire stale push receipts");
            return;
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
                return;
            }
        };

        if rows.is_empty() {
            tracing::debug!("expo receipt check: no pending tickets");
            return;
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
                return;
            }
        };

        let mut ok_count = 0usize;
        let mut error_count = 0usize;
        let mut dnr_count = 0usize;

        for result in &results {
            if result.status == "ok" {
                ok_count += 1;
                if let Err(e) = sqlx::query(
                    "UPDATE expo_push_tickets SET status = 'ok', checked_at = NOW() WHERE ticket_id = $1",
                )
                .bind(&result.ticket_id)
                .execute(&self.pool)
                .await
                {
                    tracing::warn!(
                        ticket_id = %result.ticket_id,
                        error = %e,
                        "failed to update ticket status to ok"
                    );
                }
            } else if result.is_device_not_registered() {
                dnr_count += 1;
                let expo_token = token_map
                    .get(&result.ticket_id)
                    .cloned()
                    .unwrap_or_default();
                let error_detail = result.error_detail_str();

                if let Err(e) = sqlx::query(
                    "UPDATE expo_push_tickets SET status = 'device_not_registered', checked_at = NOW(), error_detail = $2 WHERE ticket_id = $1",
                )
                .bind(&result.ticket_id)
                .bind(&error_detail)
                .execute(&self.pool)
                .await
                {
                    tracing::warn!(
                        ticket_id = %result.ticket_id,
                        error = %e,
                        "failed to update ticket status to device_not_registered"
                    );
                }

                // 유효하지 않은 토큰 삭제
                if !expo_token.is_empty() {
                    if let Err(e) = sqlx::query("DELETE FROM push_tokens WHERE token = $1")
                        .bind(&expo_token)
                        .execute(&self.pool)
                        .await
                    {
                        tracing::warn!(
                            ticket_id = %result.ticket_id,
                            error = %e,
                            "failed to delete stale push token"
                        );
                    }
                }
            } else {
                error_count += 1;
                let error_detail = result.error_detail_str();

                if let Err(e) = sqlx::query(
                    "UPDATE expo_push_tickets SET status = 'error', checked_at = NOW(), error_detail = $2 WHERE ticket_id = $1",
                )
                .bind(&result.ticket_id)
                .bind(&error_detail)
                .execute(&self.pool)
                .await
                {
                    tracing::warn!(
                        ticket_id = %result.ticket_id,
                        error = %e,
                        "failed to update ticket status to error"
                    );
                }
            }
        }

        tracing::info!(
            ok_count,
            error_count,
            device_not_registered_count = dnr_count,
            "expo receipt check complete"
        );
    }

    /// 활성화된 채널이 하나라도 있으면 true.
    #[allow(dead_code)]
    pub fn has_any_channel(&self) -> bool {
        self.kakao.is_some() || self.expo.is_some()
    }
}

impl Notifier for NotificationDispatcher {
    async fn deliver(&self, payload: &NotificationPayload) -> Delivery {
        self.send(payload).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
