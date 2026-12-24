//! Expo Push Notifications API 클라이언트.
//!
//! ## 특징
//! - API 키 불필요 (기본 사용량 무료)
//! - Expo SDK가 설치된 앱에서 발급된 `ExponentPushToken[xxx]` 형식 토큰 사용
//! - 최대 100건씩 배치 전송 지원
//! - 영수증(receipt) 기반 오류 처리 포함
//!
//! ## 엔드포인트
//! POST https://exp.host/--/api/v2/push/send

use anyhow::{Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const EXPO_PUSH_URL: &str = "https://exp.host/--/api/v2/push/send";
const EXPO_RECEIPTS_URL: &str = "https://exp.host/--/api/v2/push/getReceipts";

/// 배치당 최대 메시지 수 (Expo 제한)
const MAX_BATCH_SIZE: usize = 100;

// ── 요청 구조체 ───────────────────────────────────────────────────────────────

/// Expo push 메시지 단건.
#[derive(Debug, Serialize)]
pub struct ExpoPushMessage {
    /// 수신 토큰: `ExponentPushToken[xxx]` 형식
    pub to: String,
    /// 알림 제목
    pub title: String,
    /// 알림 본문
    pub body: String,
    /// 커스텀 데이터 (앱 내 딥링크 등)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    /// 알림음 ("default" 또는 None)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<&'static str>,
    /// Android 알림 채널 ID
    #[serde(rename = "channelId", skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<&'static str>,
    /// 뱃지 카운트 (iOS)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<u32>,
    /// 우선순위: "default" | "normal" | "high"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<&'static str>,
    /// TTL (초): 0이면 즉시 전달 불가 시 폐기
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl: Option<u64>,
}

impl ExpoPushMessage {
    /// One device's push. `data` is what a tap in the app routes on
    /// (apps/mobile/lib/pushTarget.ts).
    pub fn new(token: String, payload: &super::NotificationPayload) -> Self {
        let mut data = serde_json::json!({ "type": payload.kind });
        if let Some(id) = payload.program_id {
            data["programId"] = id.to_string().into();
        }
        if let Some(id) = payload.conversation_id {
            data["conversationId"] = id.to_string().into();
        }

        Self {
            to: token,
            title: payload.title.clone(),
            body: payload.body.clone(),
            data: Some(data),
            sound: Some("default"),
            channel_id: Some("wello-default"),
            badge: None,
            priority: Some("high"),
            ttl: Some(payload.ttl_secs),
        }
    }
}

// ── 응답 구조체 ───────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct ExpoPushResponse {
    data: Vec<ExpoPushTicket>,
}

/// 개별 메시지 전송 결과 티켓.
#[derive(Debug, Deserialize)]
pub struct ExpoPushTicket {
    /// "ok" | "error"
    pub status: String,
    /// 성공 시 영수증 조회용 ID
    #[serde(default)]
    pub id: String,
    /// 실패 원인 코드 (e.g. "DeviceNotRegistered", "MessageTooBig")
    #[serde(default)]
    pub details: Option<serde_json::Value>,
}

impl ExpoPushTicket {
    pub fn error_code(&self) -> &'static str {
        safe_error_code(self.details.as_ref())
    }

    /// What this ticket says of its device. A device that is gone is no
    /// receiver; a rate limit passes, and a refused credential is corrected
    /// at Expo, so a retry can deliver either.
    pub fn delivery(&self) -> super::Delivery {
        match (self.status.as_str(), self.error_code()) {
            ("ok", _) => super::Delivery::Accepted,
            (_, "DeviceNotRegistered") => super::Delivery::NoChannel,
            (_, code) if RETRYABLE_ERRORS.contains(&code) => super::Delivery::NotAccepted,
            _ => super::Delivery::Failed,
        }
    }
}

/// Apple or Google refused our credential, whatever the message or device.
const CREDENTIAL_ERRORS: [&str; 2] = ["InvalidCredentials", "MismatchSenderId"];

/// Refusals of a push that certainly did not arrive and may on a later try.
pub const RETRYABLE_ERRORS: [&str; 3] = [
    CREDENTIAL_ERRORS[0],
    CREDENTIAL_ERRORS[1],
    "MessageRateExceeded",
];

// Provider messages can echo a recipient token or payload. Only known codes
// may enter logs or the durable receipt table.
fn safe_error_code(details: Option<&serde_json::Value>) -> &'static str {
    match details
        .and_then(|value| value.get("error"))
        .and_then(|value| value.as_str())
    {
        Some("DeviceNotRegistered") => "DeviceNotRegistered",
        Some("MessageTooBig") => "MessageTooBig",
        Some("MessageRateExceeded") => "MessageRateExceeded",
        Some("MismatchSenderId") => "MismatchSenderId",
        Some("InvalidCredentials") => "InvalidCredentials",
        _ => "UnknownProviderError",
    }
}

#[derive(Debug, Serialize)]
struct ReceiptRequest {
    ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ReceiptResponse {
    data: std::collections::HashMap<String, ReceiptEntry>,
}

#[derive(Debug, Deserialize)]
struct ReceiptEntry {
    status: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    details: Option<serde_json::Value>,
}

/// 영수증 조회 결과 단건.
#[derive(Debug)]
pub struct ReceiptResult {
    /// 조회한 티켓 ID
    pub ticket_id: String,
    /// "ok" | "error"
    pub status: String,
    /// 실패 시 에러 메시지
    pub error_message: Option<String>,
    /// 실패 원인 코드 등 (e.g. `{"error": "DeviceNotRegistered"}`)
    pub details: Option<serde_json::Value>,
}

impl ReceiptResult {
    /// `DeviceNotRegistered` 오류인지 여부.
    pub fn is_device_not_registered(&self) -> bool {
        self.details
            .as_ref()
            .and_then(|d| d.get("error"))
            .and_then(|e| e.as_str())
            .map(|s| s == "DeviceNotRegistered")
            .unwrap_or(false)
    }

    pub fn is_credential_error(&self) -> bool {
        self.status != "ok" && CREDENTIAL_ERRORS.contains(&safe_error_code(self.details.as_ref()))
    }

    /// 영수증 에러 상세를 단일 문자열로 반환한다 (DB 저장용).
    pub fn error_detail_str(&self) -> Option<String> {
        if self.status == "ok" && self.error_message.is_none() && self.details.is_none() {
            None
        } else {
            Some(safe_error_code(self.details.as_ref()).to_string())
        }
    }
}

// ── 클라이언트 ────────────────────────────────────────────────────────────────

/// Expo Push Notifications API 클라이언트.
///
/// API 키 불필요. `new()`로 바로 생성 가능.
pub struct ExpoPushClient {
    http: Client,
}

impl ExpoPushClient {
    /// 새 클라이언트를 생성한다. 환경변수 불필요.
    pub fn new() -> Result<Self> {
        let http = Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent("wello-worker/0.1")
            .build()
            .context("failed to build HTTP client")?;
        Ok(Self { http })
    }

    /// 메시지 목록을 배치로 전송한다 (최대 100건씩 자동 분할). 단건도 이 경로를 쓴다.
    ///
    /// 반환되는 `Vec<ExpoPushTicket>`의 순서는 입력 메시지 순서와 일치한다.
    pub async fn send_batch(&self, messages: &[ExpoPushMessage]) -> Result<Vec<ExpoPushTicket>> {
        if messages.is_empty() {
            return Ok(vec![]);
        }

        let mut all_tickets = Vec::with_capacity(messages.len());

        for chunk in messages.chunks(MAX_BATCH_SIZE) {
            match self.send_chunk(chunk).await {
                Ok(tickets) => all_tickets.extend(tickets),
                Err(error) if all_tickets.is_empty() => return Err(error),
                // Earlier chunks were taken: the rest have no ticket, and the
                // caller sees fewer tickets than messages.
                Err(error) => {
                    tracing::warn!(%error, "expo push stopped after a taken batch");
                    break;
                }
            }
        }

        Ok(all_tickets)
    }

    /// 단일 청크(최대 100건)를 Expo API에 POST한다.
    async fn send_chunk(&self, messages: &[ExpoPushMessage]) -> Result<Vec<ExpoPushTicket>> {
        tracing::debug!(count = messages.len(), "sending expo push batch");

        let resp = self
            .http
            .post(EXPO_PUSH_URL)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .json(messages)
            .send()
            .await
            .map_err(|e| super::request_error("expo push", e))?;

        let status = resp.status();
        if !status.is_success() {
            return Err(super::status_error("expo push", status));
        }
        let raw = super::read_provider_response(resp, "expo push").await?;

        let parsed: ExpoPushResponse =
            serde_json::from_str(&raw).context("expo push response parse failed")?;

        // 개별 티켓 결과 로깅
        for ticket in &parsed.data {
            if ticket.status == "error" {
                tracing::warn!(
                    ticket_id = %ticket.id,
                    error_code = ticket.error_code(),
                    "expo push ticket error"
                );
            } else {
                tracing::debug!(ticket_id = %ticket.id, "expo push ticket ok");
            }
        }

        Ok(parsed.data)
    }

    /// 티켓 ID 목록으로 영수증을 조회한다.
    ///
    /// 반환: `Vec<ReceiptResult>` — 각 티켓의 조회 결과.
    /// `DeviceNotRegistered` 여부는 `ReceiptResult::is_device_not_registered()`로 확인한다.
    pub async fn check_receipts(&self, ticket_ids: &[String]) -> Result<Vec<ReceiptResult>> {
        if ticket_ids.is_empty() {
            return Ok(vec![]);
        }

        let req = ReceiptRequest {
            ids: ticket_ids.to_vec(),
        };

        let resp = self
            .http
            .post(EXPO_RECEIPTS_URL)
            .header("Content-Type", "application/json")
            .json(&req)
            .send()
            .await
            .context("expo receipts HTTP request failed")?;

        let status = resp.status();
        let raw = super::read_provider_response(resp, "expo receipts").await?;

        if !status.is_success() {
            anyhow::bail!("expo receipts HTTP error: status={}", status);
        }

        let parsed: ReceiptResponse =
            serde_json::from_str(&raw).context("expo receipts parse failed")?;

        let mut results = Vec::with_capacity(parsed.data.len());

        for (id, entry) in parsed.data {
            if entry.status != "ok" {
                tracing::warn!(
                    receipt_id = %id,
                    error_code = safe_error_code(entry.details.as_ref()),
                    "expo receipt error"
                );
            }
            results.push(ReceiptResult {
                ticket_id: id,
                status: entry.status,
                error_message: if entry.message.is_empty() {
                    None
                } else {
                    Some(entry.message)
                },
                details: entry.details,
            });
        }

        Ok(results)
    }
}

impl Default for ExpoPushClient {
    fn default() -> Self {
        Self::new().expect("failed to create ExpoPushClient")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_channel_and_program_deeplink_match_the_mobile_contract() {
        let program = uuid::Uuid::new_v4();
        let mut payload = super::super::tests::payload(uuid::Uuid::new_v4());
        payload.program_id = Some(program);
        payload.ttl_secs = 600;
        let message = ExpoPushMessage::new("ExpoPushToken[fixture]".into(), &payload);
        let json = serde_json::to_value(message).unwrap();
        assert_eq!(json["data"]["type"], "program_deadline");
        assert_eq!(json["ttl"], 600);
        assert!(json["data"].get("conversationId").is_none());
        assert_eq!(json["channelId"], "wello-default");
        assert!(json.get("channel_id").is_none());
        assert_eq!(json["data"]["programId"], program.to_string());
    }

    /// Nothing here can read a compressed answer: asking for one turned a
    /// delivered batch into a failure (push audit P10).
    #[test]
    fn no_request_asks_for_a_compressed_answer() {
        let source = include_str!("expo_push.rs");
        let header = ["Accept", "Encoding"].join("-");
        assert!(!source.contains(&header));
    }

    #[test]
    fn a_refused_credential_is_tried_again() {
        use super::super::Delivery;
        let ticket = |error: &str| ExpoPushTicket {
            status: "error".into(),
            id: String::new(),
            details: Some(serde_json::json!({ "error": error })),
        };
        for (error, outcome) in [
            ("InvalidCredentials", Delivery::NotAccepted),
            ("MismatchSenderId", Delivery::NotAccepted),
            ("MessageRateExceeded", Delivery::NotAccepted),
            ("MessageTooBig", Delivery::Failed),
            ("DeviceNotRegistered", Delivery::NoChannel),
        ] {
            assert_eq!(ticket(error).delivery(), outcome, "{error}");
        }
    }

    #[test]
    fn recipient_and_payload_reflections_never_enter_receipt_errors() {
        let result = ReceiptResult {
            ticket_id: "fixture".into(),
            status: "error".into(),
            error_message: Some(
                "Invalid token ExpoPushToken[secret-device] for 01000000000".into(),
            ),
            details: Some(
                serde_json::json!({"error":"DeviceNotRegistered", "token":"secret-device", "body":"private"}),
            ),
        };
        assert_eq!(
            result.error_detail_str().as_deref(),
            Some("DeviceNotRegistered")
        );
        assert_eq!(
            safe_error_code(Some(&serde_json::json!({"error":"untrusted-secret"}))),
            "UnknownProviderError"
        );
    }
}
