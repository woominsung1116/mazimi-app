use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthUser;

// ── Notification preferences types ──────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct NotifChannels {
    pub in_app: bool,
    pub push: bool,
    pub kakao: bool,
    pub email: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateNotifPrefRequest {
    pub deadline: bool,
    pub new_program: bool,
    pub profile_update: bool,
    pub channels: NotifChannels,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
struct NotifPrefRow {
    user_id: Uuid,
    notify_deadline: bool,
    notify_new_program: bool,
    notify_profile_update: bool,
    channel_in_app: bool,
    channel_push: bool,
    channel_kakao: bool,
    channel_email: bool,
    updated_at: chrono::DateTime<chrono::Utc>,
}

// ── Request / Response types ────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct PaginationQuery {
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}

fn default_limit() -> i64 {
    20
}

#[derive(Debug, Deserialize)]
pub struct AlertPreferenceRequest {
    pub program_id: Uuid,
    pub enabled: bool,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
struct AlertDeliveryRow {
    id: Uuid,
    user_id: Uuid,
    program_id: Uuid,
    alert_type: String,
    alert_date: NaiveDate,
    read_at: Option<chrono::DateTime<chrono::Utc>>,
    // program info (joined)
    program_title: String,
    official_url: Option<String>,
    deadline_at: Option<chrono::DateTime<chrono::Utc>>,
    application_end_at: Option<chrono::DateTime<chrono::Utc>>,
    /// The Korean day of the earliest deadline column, the day the worker
    /// alerted on (`deadline_date_sql`, audit L9).
    deadline_date: Option<NaiveDate>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
struct AlertSubscriptionRow {
    program_id: Uuid,
    enabled: bool,
    program_title: String,
}

/// The deadline the alert worker reads: the effective one of
/// `catalogue_programs` (a closed row has no alert ahead).
pub(crate) async fn deadline<'e, E: sqlx::PgExecutor<'e>>(
    executor: E,
    program: Uuid,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<chrono::DateTime<chrono::Utc>>>(
        "SELECT LEAST(deadline_at, application_end_at, benefit_valid_until)
         FROM catalogue_programs WHERE id = $1",
    )
    .bind(program)
    .fetch_optional(executor)
    .await
    .map(Option::flatten)
}

/// Why no deadline alert can go out for `deadline`; `None` when one can.
pub(crate) fn no_alert_reason(
    deadline: Option<chrono::DateTime<chrono::Utc>>,
) -> Option<&'static str> {
    if deadline.is_none() {
        return Some("마감일 정보가 없어 마감 알림을 켤 수 없어요.");
    }
    (!mazimi_core::intake::alert_can_fire(deadline, chrono::Utc::now()))
        .then_some("마감 전에 알림을 보낼 날이 남지 않았어요.")
}

/// A user's deadline alert on one programme. The bell, the assistant and its
/// buttons all read this one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Subscription {
    /// Stored as on. Kept while no alert can go out: it alerts again once the
    /// source gives a date, and can be switched off at any time.
    pub subscribed: bool,
    /// Why no alert can go out ([`no_alert_reason`]).
    pub blocked: Option<&'static str>,
}

impl Subscription {
    /// Shown as on: subscribed, and an alert can go out.
    pub fn on(&self) -> bool {
        self.subscribed && self.blocked.is_none()
    }
}

pub(crate) async fn subscription(
    connection: &mut sqlx::PgConnection,
    user: Uuid,
    program: Uuid,
) -> Result<Subscription, sqlx::Error> {
    let subscribed = sqlx::query_scalar(
        "SELECT enabled FROM alert_subscriptions WHERE user_id = $1 AND program_id = $2",
    )
    .bind(user)
    .bind(program)
    .fetch_optional(&mut *connection)
    .await?
    .unwrap_or(false);
    Ok(Subscription {
        subscribed,
        blocked: no_alert_reason(deadline(connection, program).await?),
    })
}

// ── Handlers ────────────────────────────────────────────────────────────────

/// GET /api/v1/alerts?limit=20&offset=0
/// The authenticated user's ID is taken from the JWT — no client-supplied user_id accepted.
pub async fn list_alerts(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Query(q): Query<PaginationQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth_user.id;
    let limit = q.limit.clamp(1, 100);
    let offset = q.offset.max(0);

    let deliveries = sqlx::query_as::<_, AlertDeliveryRow>(&format!(
        r#"
        SELECT
            ad.id,
            ad.user_id,
            ad.program_id,
            ad.alert_type,
            ad.alert_date,
            ad.read_at,
            p.title  AS program_title,
            p.official_url,
            shown.deadline_at,
            shown.application_end_at,
            {deadline} AS deadline_date
        FROM alert_deliveries ad
        JOIN programs p ON p.id = ad.program_id
        -- The dates every screen shows (catalogue_programs), else the row's own.
        CROSS JOIN LATERAL (
            SELECT deadline_at, application_end_at, benefit_valid_until
              FROM catalogue_programs WHERE id = p.id
            UNION ALL
            SELECT p.deadline_at, p.application_end_at, p.benefit_valid_until
             WHERE NOT EXISTS (SELECT 1 FROM catalogue_programs WHERE id = p.id)
        ) shown
        WHERE ad.user_id = $1 AND ad.in_app_visible AND NOT {withheld}
        ORDER BY ad.alert_date DESC, ad.created_at DESC
        LIMIT $2 OFFSET $3
        "#,
        deadline = mazimi_core::deadline_date_sql("shown"),
        withheld = mazimi_core::withheld::withheld_sql("p"),
    ))
    .bind(user_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    // Visibility is captured when a delivery is created. Toggling the current
    // preference must not erase history or reveal old push-only deliveries.
    // A delivery about a withheld source's row (금융 콘텐츠 운영 E안) is
    // neither listed nor counted.
    let visible = format!(
        "FROM alert_deliveries ad JOIN programs p ON p.id = ad.program_id \
         WHERE ad.user_id = $1 AND ad.in_app_visible AND NOT {}",
        mazimi_core::withheld::withheld_sql("p")
    );
    let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) {visible}"))
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .map_err(crate::errors::internal_error)?;

    let unread: i64 =
        sqlx::query_scalar(&format!("SELECT COUNT(*) {visible} AND ad.read_at IS NULL"))
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .map_err(crate::errors::internal_error)?;

    Ok(Json(json!({
        "total": total,
        "limit": limit,
        "offset": offset,
        "unread": unread,
        "items": deliveries
    })))
}

/// POST /api/v1/alerts/read-all
/// The authenticated user's ID is taken from the JWT — no client-supplied user_id accepted.
/// Marks every in-app-visible, unread delivery belonging to the caller as read.
pub async fn mark_all_read(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth_user.id;

    let result = sqlx::query(
        "UPDATE alert_deliveries SET read_at = now() \
         WHERE user_id = $1 AND in_app_visible AND read_at IS NULL",
    )
    .bind(user_id)
    .execute(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    Ok(Json(json!({ "updated": result.rows_affected() as i64 })))
}

/// GET /api/v1/alerts/preferences/{program_id}
/// The authenticated user's ID is taken from the JWT — no client-supplied user_id accepted.
pub async fn get_preference(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Path(program_id): Path<Uuid>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth_user.id;

    // program 존재 확인 (upsert_preferences와 동일한 기준: active만 허용)
    let program_exists: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM programs WHERE id = $1 AND is_active = true AND NOT {})",
        mazimi_core::withheld::withheld_sql("programs")
    ))
    .bind(program_id)
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    if !program_exists {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "program not found or inactive" })),
        ));
    }

    // 구독 행이 없으면 알림을 받은 적이 없는 것이므로 enabled=false가 맞다.
    // A subscription whose programme has no alert day ahead answers
    // enabled=false, subscribed=true.
    let mut connection = pool
        .acquire()
        .await
        .map_err(crate::errors::internal_error)?;
    let alert = subscription(&mut connection, user_id, program_id)
        .await
        .map_err(crate::errors::internal_error)?;

    Ok(Json(json!({
        "program_id": program_id,
        "enabled": alert.on(),
        "subscribed": alert.subscribed
    })))
}

/// POST /api/v1/alerts/preferences
/// The authenticated user's ID is taken from the JWT — no client-supplied user_id accepted.
pub async fn upsert_preferences(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Json(payload): Json<AlertPreferenceRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth_user.id;

    // program 존재 확인. Turning an alert off is always allowed, also on a
    // closed programme and one no longer provided (금융 콘텐츠 운영 E안);
    // turning one on is not.
    let program_exists: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM programs WHERE id = $1 AND (NOT $2 OR (is_active = true AND NOT {})))",
        mazimi_core::withheld::withheld_sql("programs")
    ))
    .bind(payload.program_id)
    .bind(payload.enabled)
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    if !program_exists {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "program not found or inactive" })),
        ));
    }

    // Never "on" where no alert can go out. The apps in use show an error
    // here as "알림 설정을 바꾸지 못했어요" and keep the bell off.
    if payload.enabled {
        let deadline = deadline(&pool, payload.program_id)
            .await
            .map_err(crate::errors::internal_error)?;
        if let Some(reason) = no_alert_reason(deadline) {
            return Err((
                StatusCode::CONFLICT,
                Json(json!({ "error": reason, "code": "no_deadline" })),
            ));
        }
    }

    // upsert alert_subscriptions
    sqlx::query(
        r#"
        INSERT INTO alert_subscriptions (id, user_id, program_id, enabled, created_at, updated_at)
        VALUES ($1, $2, $3, $4, now(), now())
        ON CONFLICT (user_id, program_id) DO UPDATE
            SET enabled    = EXCLUDED.enabled,
                updated_at = now()
        "#,
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(payload.program_id)
    .bind(payload.enabled)
    .execute(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    // 현재 구독 목록 반환 (enabled=true인 것만)
    let subscriptions = sqlx::query_as::<_, AlertSubscriptionRow>(&format!(
        r#"
        SELECT
            asub.program_id,
            asub.enabled,
            p.title AS program_title
        FROM alert_subscriptions asub
        JOIN programs p ON p.id = asub.program_id
        WHERE asub.user_id = $1 AND NOT {withheld}
        ORDER BY asub.updated_at DESC
        "#,
        withheld = mazimi_core::withheld::withheld_sql("p"),
    ))
    .bind(user_id)
    .fetch_all(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    Ok(Json(json!({
        "user_id": user_id,
        "updated": {
            "program_id": payload.program_id,
            "enabled": payload.enabled
        },
        "subscriptions": subscriptions
    })))
}

/// GET /api/v1/alerts/notification-preferences
/// The authenticated user's ID is taken from the JWT — no client-supplied user_id accepted.
pub async fn get_notification_preferences(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth_user.id;

    // Ensure a default row exists (no-op if already present).
    sqlx::query(
        "INSERT INTO notification_preferences (user_id) VALUES ($1) ON CONFLICT (user_id) DO NOTHING",
    )
    .bind(user_id)
    .execute(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    let row = sqlx::query_as::<_, NotifPrefRow>(
        r#"
        SELECT
            user_id,
            notify_deadline,
            notify_new_program,
            notify_profile_update,
            channel_in_app,
            channel_push,
            channel_kakao,
            channel_email,
            updated_at
        FROM notification_preferences
        WHERE user_id = $1
        "#,
    )
    .bind(user_id)
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    // A deadline alert is on and still to come; as in the worker's alerts.rs,
    // none is for a programme applied to or given up. A phone that cannot
    // receive it is told so by the app (lib/pushNotice.ts).
    let alerts_on: bool = sqlx::query_scalar(
        "SELECT EXISTS(
             SELECT 1 FROM alert_subscriptions s
              CROSS JOIN LATERAL (
                  SELECT LEAST(deadline_at, application_end_at, benefit_valid_until) AS ends
                    FROM catalogue_programs WHERE id = s.program_id) p
              WHERE s.user_id = $1 AND s.enabled AND p.ends > now()
                AND NOT EXISTS (SELECT 1 FROM user_program_states ups
                                 WHERE ups.user_id = s.user_id AND ups.program_id = s.program_id
                                   AND ups.state IN ('applied','waiting','received','abandoned')))",
    )
    .bind(user_id)
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    Ok(Json(json!({
        "user_id": row.user_id,
        "deadline": row.notify_deadline,
        "new_program": row.notify_new_program,
        "profile_update": row.notify_profile_update,
        "alerts_on": alerts_on,
        "channels": {
            "in_app": row.channel_in_app,
            "push": row.channel_push,
            "kakao": row.channel_kakao,
            "email": row.channel_email
        },
        "updated_at": row.updated_at
    })))
}

/// PUT /api/v1/alerts/notification-preferences
/// The authenticated user's ID is taken from the JWT — no client-supplied user_id accepted.
/// Body: { deadline, new_program, profile_update, channels: { in_app, push, kakao, email } }
pub async fn update_notification_preferences(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Json(payload): Json<UpdateNotifPrefRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth_user.id;

    let row = sqlx::query_as::<_, NotifPrefRow>(
        r#"
        INSERT INTO notification_preferences (
            user_id,
            notify_deadline,
            notify_new_program,
            notify_profile_update,
            channel_in_app,
            channel_push,
            channel_kakao,
            channel_email,
            updated_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now())
        ON CONFLICT (user_id) DO UPDATE
            SET notify_deadline       = EXCLUDED.notify_deadline,
                notify_new_program    = EXCLUDED.notify_new_program,
                notify_profile_update = EXCLUDED.notify_profile_update,
                channel_in_app        = EXCLUDED.channel_in_app,
                channel_push          = EXCLUDED.channel_push,
                channel_kakao         = EXCLUDED.channel_kakao,
                channel_email         = EXCLUDED.channel_email,
                updated_at            = now()
        RETURNING
            user_id,
            notify_deadline,
            notify_new_program,
            notify_profile_update,
            channel_in_app,
            channel_push,
            channel_kakao,
            channel_email,
            updated_at
        "#,
    )
    .bind(user_id)
    .bind(payload.deadline)
    .bind(payload.new_program)
    .bind(payload.profile_update)
    .bind(payload.channels.in_app)
    .bind(payload.channels.push)
    .bind(payload.channels.kakao)
    .bind(payload.channels.email)
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    Ok(Json(json!({
        "user_id": row.user_id,
        "deadline": row.notify_deadline,
        "new_program": row.notify_new_program,
        "profile_update": row.notify_profile_update,
        "channels": {
            "in_app": row.channel_in_app,
            "push": row.channel_push,
            "kakao": row.channel_kakao,
            "email": row.channel_email
        },
        "updated_at": row.updated_at
    })))
}
