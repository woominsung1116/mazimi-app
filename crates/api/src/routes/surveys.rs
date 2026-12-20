//! Admin-edited, versioned benefit questions. Survey answers never change
//! a profile, application, push preference or eligibility decision.
use crate::auth::{AdminUser, AuthUser};
use crate::errors::internal_error as db;
use crate::routes::events::published;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::HashSet;
use uuid::Uuid;

type Error = (StatusCode, Json<Value>);
type Response = Result<Json<Value>, Error>;

fn invalid(reason: &str) -> Error {
    (StatusCode::BAD_REQUEST, Json(json!({"error": reason})))
}
fn unavailable() -> Error {
    (
        StatusCode::CONFLICT,
        Json(json!({"error": "이미 참여했거나 지금은 참여할 수 없는 설문이에요."})),
    )
}
fn today() -> NaiveDate {
    (Utc::now() + Duration::hours(9)).date_naive()
}
fn interest_enabled() -> bool {
    std::env::var("MAZIMI_INTEREST_SURVEYS_ENABLED").as_deref() == Ok("true")
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Question {
    text: String,
    options: [String; 4],
    /// Zero-based question numbers. None ends this path. Only forward
    /// edges are valid. IDs are frozen once this version is public.
    #[serde(default)]
    next: [Option<usize>; 4],
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Interest {
    program_id: Uuid,
    days: i32,
    min_days: i32,
    gap_days: i32,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    name: String,
    title: String,
    caption: String,
    art: String,
    questions: Vec<Question>,
    #[serde(default)]
    interest: Option<Interest>,
}
fn valid_text(s: &str, limit: usize) -> bool {
    !s.trim().is_empty()
        && s.trim() == s
        && s.chars().count() <= limit
        && !s.chars().any(char::is_control)
}

impl Payload {
    fn validate(&self) -> Result<(), Error> {
        if !valid_text(&self.name, 45)
            || !valid_text(&self.title, 26)
            || !valid_text(&self.caption, 12)
            || !matches!(
                self.art.as_str(),
                "policy" | "benefit" | "books" | "welcome"
            )
        {
            return Err(invalid(
                "이름, 제목, 버튼 문구와 앱 이미지를 확인해 주세요.",
            ));
        }
        if self.questions.is_empty() || self.questions.len() > 21 {
            return Err(invalid("문항 수를 확인해 주세요."));
        }
        let mut depth = vec![0; self.questions.len()];
        depth[0] = 1;
        for (index, q) in self.questions.iter().enumerate() {
            if !valid_text(&q.text, 45)
                || !q.options.iter().all(|s| valid_text(s, 16))
                || q.options.iter().collect::<HashSet<_>>().len() != 4
            {
                return Err(invalid("질문과 서로 다른 선택지 네 개를 입력해 주세요."));
            }
            if depth[index] == 0 || depth[index] > 3 {
                return Err(invalid("모든 분기는 1~3문항 안에 끝나야 해요."));
            }
            for next in q.next.iter().flatten().copied() {
                if next <= index || next >= depth.len() {
                    return Err(invalid("연결할 다음 문항을 확인해 주세요."));
                }
                depth[next] = depth[next].max(1 + depth[index]);
            }
        }
        if let Some(target) = &self.interest {
            if self.questions.len() != 1
                || !(2..=90).contains(&target.days)
                || !(2..=target.days).contains(&target.min_days)
                || !(1..=365).contains(&target.gap_days)
            {
                return Err(invalid(
                    "관심 설문은 한 문항과 유효한 관심 기간, 최소 활동 일수, 노출 간격이 필요해요.",
                ));
            }
        }
        Ok(())
    }

    fn answers(&self, chosen: &[usize]) -> Option<Vec<i16>> {
        if chosen.is_empty() || chosen.len() > 3 {
            return None;
        }
        let mut index = Some(0usize);
        let mut result = Vec::new();
        for &answer in chosen {
            let i = index?;
            index = *self.questions.get(i)?.next.get(answer)?;
            result.push((i * 4 + answer) as i16);
        }
        index.is_none().then_some(result)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manage {
    action: String,
    id: Option<Uuid>,
    revision: Option<i32>,
    copy_from: Option<Uuid>,
    starts: Option<NaiveDate>,
    ends: Option<NaiveDate>,
    payload: Option<Payload>,
}

pub async fn manage(
    AdminUser(admin): AdminUser,
    State(pool): State<PgPool>,
    Json(input): Json<Manage>,
) -> Response {
    let mut tx = pool.begin().await.map_err(db)?;
    // Serialize rare admin edits, including two simultaneous publications
    // when there is no existing row yet. Readers are unaffected.
    sqlx::query("LOCK TABLE benefit_surveys IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let (id, revision) = if input.action == "discard" {
        sqlx::query_as::<_, (Uuid, i32)>(
            "UPDATE benefit_surveys SET state='discarded', payload='{}'::jsonb,
                    revision=revision+1, updated_at=now()
             WHERE id=$1 AND revision=$2 AND state='draft' RETURNING id,revision",
        )
        .bind(input.id)
        .bind(input.revision)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or_else(|| invalid("삭제할 초안을 다시 확인해 주세요."))?
    } else if input.action == "end" {
        sqlx::query_as::<_, (Uuid, i32)>(
            "UPDATE benefit_surveys SET state='ended', revision=revision+1, updated_at=now()
             WHERE id=$1 AND revision=$2 AND state='published' RETURNING id,revision",
        )
        .bind(input.id)
        .bind(input.revision)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or_else(|| invalid("종료할 게시 버전을 다시 확인해 주세요."))?
    } else {
        let publish = match input.action.as_str() {
            "draft" => false,
            "publish" => true,
            _ => return Err(invalid("처리할 수 없는 요청이에요.")),
        };
        let (Some(starts), Some(ends), Some(payload)) = (input.starts, input.ends, input.payload)
        else {
            return Err(invalid("설문 내용과 기간을 입력해 주세요."));
        };
        payload.validate()?;
        let surface = if payload.interest.is_some() {
            "interest"
        } else {
            "home"
        };
        if ends < starts || (ends - starts).num_days() > 365 || (publish && ends < today()) {
            return Err(invalid(
                "시작일과 종료일을 확인해 주세요. 게시 기간은 최대 366일이에요.",
            ));
        }
        if publish {
            if let Some(target) = &payload.interest {
                if !interest_enabled() {
                    return Err(invalid("관심 설문은 노출 조건 검증 후 게시할 수 있어요."));
                }
                let public = sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT FROM current_programs WHERE id=$1)",
                )
                .bind(target.program_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                if !public {
                    return Err(invalid("관심 조건에 쓸 공개 혜택을 확인해 주세요."));
                }
            }
            let conflict = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM benefit_surveys WHERE state='published'
                 AND surface=$1 AND starts <= $3 AND ends >= $2)",
            )
            .bind(surface)
            .bind(starts)
            .bind(ends)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            if conflict {
                return Err(invalid(
                    "같은 위치에 게시 중이거나 예약된 설문과 기간이 겹쳐요.",
                ));
            }
        }
        let state = if publish { "published" } else { "draft" };
        if let Some(id) = input.id {
            if input.copy_from.is_some() {
                return Err(invalid("새 버전에는 원본 ID만 지정해 주세요."));
            }
            sqlx::query_as::<_, (Uuid, i32)>(
                "UPDATE benefit_surveys SET payload=$3, surface=$4, starts=$5, ends=$6,
                   state=$7, revision=revision+1, updated_at=now()
                 WHERE id=$1 AND state='draft' AND revision=$2 RETURNING id,revision",
            )
            .bind(id)
            .bind(input.revision)
            .bind(sqlx::types::Json(payload))
            .bind(surface)
            .bind(starts)
            .bind(ends)
            .bind(state)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .ok_or_else(|| invalid("다른 변경이 있어요. 목록을 다시 불러와 주세요."))?
        } else {
            let (family, version) = if let Some(source) = input.copy_from {
                sqlx::query_as::<_,(Uuid,i32)>(
                    "SELECT family_id,max(version)+1 FROM benefit_surveys WHERE family_id =
                       (SELECT family_id FROM benefit_surveys WHERE id=$1 AND state IN ('published','ended')) GROUP BY family_id")
                    .bind(source).fetch_optional(&mut *tx).await.map_err(db)?.ok_or_else(||invalid("원본 설문을 확인해 주세요."))?
            } else {
                (Uuid::new_v4(), 1)
            };
            sqlx::query_as::<_, (Uuid, i32)>(
                "INSERT INTO benefit_surveys(family_id,version,state,surface,starts,ends,payload)
                 VALUES($1,$2,$3,$4,$5,$6,$7) RETURNING id, revision",
            )
            .bind(family)
            .bind(version)
            .bind(state)
            .bind(surface)
            .bind(starts)
            .bind(ends)
            .bind(sqlx::types::Json(payload))
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?
        }
    };
    sqlx::query(
        "INSERT INTO benefit_survey_audit(survey_id,actor_id,action,revision) VALUES ($1,$2,$3,$4)",
    )
    .bind(id)
    .bind(admin.id)
    .bind(input.action)
    .bind(revision)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)?;
    Ok(Json(json!({"id":id,"revision":revision})))
}

#[derive(sqlx::FromRow)]
struct Campaign {
    id: Uuid,
    version: i32,
    starts: NaiveDate,
    ends: NaiveDate,
    payload: sqlx::types::Json<Payload>,
}
impl Campaign {
    fn client(&self) -> Value {
        let p = &self.payload.0;
        // Internal name, targeting policy and signals never leave this service.
        json!({"id":self.id,"version":self.version,"title":p.title,"caption":p.caption,
               "art":p.art,"questions":p.questions,"starts":self.starts,"ends":self.ends})
    }
}

async fn eligible(
    tx: &mut Transaction<'_, Postgres>,
    target: &Interest,
    pseudo: Uuid,
) -> Result<bool, Error> {
    // Only activity on a live item on distinct days counts. Never match
    // people on raw search text, chat, answers or personal field values.
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM current_programs WHERE id=$2)
          AND (SELECT count(DISTINCT (occurred_at AT TIME ZONE 'Asia/Seoul')::date)
            FROM behavior_events WHERE pseudo_id=$1 AND program_id=$2
            AND event_type IN ('detail_view','save','outbound_click')
            AND occurred_at BETWEEN now()-make_interval(days=>$3) AND now()) >= $4
          AND NOT EXISTS (SELECT FROM benefit_survey_participation p JOIN benefit_surveys s ON p.survey_id=s.id
            WHERE pseudo_id=$1 AND s.surface='interest' AND p.first_seen >= now()-make_interval(days=>$5))")
      .bind(pseudo).bind(target.program_id).bind(target.days).bind(target.min_days as i64).bind(target.gap_days)
      .fetch_one(&mut **tx).await.map_err(db)
}

pub async fn current(
    user: AuthUser,
    State(pool): State<PgPool>,
    Path(surface): Path<String>,
) -> Response {
    let empty = || Ok(Json(json!({"survey":null})));
    if surface != "home" && (surface != "interest" || !interest_enabled()) {
        return empty();
    }
    let mut tx = pool.begin().await.map_err(db)?;
    let campaign = sqlx::query_as::<_, Campaign>(
        "SELECT s.id,s.version,s.starts,s.ends,s.payload FROM benefit_surveys s
         WHERE s.state='published' AND s.surface=$1 AND $2 BETWEEN s.starts AND s.ends
         AND NOT EXISTS (SELECT FROM behavior_opt_outs WHERE user_id=$3)
         AND NOT EXISTS (SELECT FROM benefit_survey_participation a JOIN behavior_pseudonyms b USING(pseudo_id)
                         WHERE b.user_id=$3 AND a.survey_id=s.id
                          AND (a.completed_at IS NOT NULL OR s.surface='interest'))
         ORDER BY s.updated_at DESC LIMIT 1")
        .bind(&surface).bind(today()).bind(user.id).fetch_optional(&mut *tx).await.map_err(db)?;
    let Some(campaign) = campaign else {
        return empty();
    };
    if let Some(target) = &campaign.payload.interest {
        let Some(pseudo) = sqlx::query_scalar::<_, Uuid>(
            "SELECT pseudo_id FROM behavior_pseudonyms WHERE user_id=$1",
        )
        .bind(user.id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        else {
            return empty();
        };
        if !eligible(&mut tx, target, pseudo).await? {
            return empty();
        }
    }
    tx.commit().await.map_err(db)?;
    Ok(Json(json!({"survey":campaign.client()})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Participation {
    action: String,
    choices: Option<Vec<usize>>,
}

pub async fn answer(
    user: AuthUser,
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Json(data): Json<Participation>,
) -> Response {
    let mut tx = pool.begin().await.map_err(db)?;
    let campaign = sqlx::query_as::<_, Campaign>(
        "SELECT id,version,starts,ends,payload FROM benefit_surveys
          WHERE id=$1 AND state='published' AND $2 BETWEEN starts AND ends FOR SHARE",
    )
    .bind(id)
    .bind(today())
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?
    .ok_or_else(unavailable)?;
    let target = campaign.payload.interest.as_ref();
    if target.is_some() && !interest_enabled() {
        return Err(unavailable());
    }
    let pseudo = sqlx::query_scalar::<_, Option<Uuid>>("SELECT behavior_pseudo_id($1)")
        .bind(user.id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?
        .ok_or_else(unavailable)?;
    // Duplicate network deliveries, parallel tabs and simultaneous campaigns
    // are serialized per member. There can be only one completed answer.
    sqlx::query("SELECT FROM behavior_pseudonyms WHERE pseudo_id=$1 FOR UPDATE")
        .bind(pseudo)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    let existing = sqlx::query_as::<_, (bool, bool, Option<Vec<i16>>)>(
        "SELECT started_at IS NOT NULL, dismissed_at IS NOT NULL, choices
         FROM benefit_survey_participation WHERE survey_id=$1 AND pseudo_id=$2",
    )
    .bind(id)
    .bind(pseudo)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let complete = data.action == "complete";
    if !complete && data.choices.is_some() {
        return Err(invalid("선택값은 응답을 보낼 때만 입력해 주세요."));
    }
    if let Some((_, _, Some(previous))) = &existing {
        if complete
            && campaign
                .payload
                .answers(data.choices.as_deref().unwrap_or_default())
                .as_ref()
                == Some(previous)
        {
            return Ok(Json(json!({"completed":true})));
        }
        return Err(unavailable());
    }
    if let Some(target) = target {
        // Interests get at most one exposure per version. Claim it before
        // displaying the popup. A duplicate claim must not show a second one.
        match &existing {
            None if data.action == "show" && eligible(&mut tx, target, pseudo).await? => {}
            Some((_, false, _)) if matches!(data.action.as_str(), "dismiss" | "complete") => {}
            _ => return Err(unavailable()),
        }
    }
    match data.action.as_str() {
        "show" | "start" => {
            let start = data.action == "start" || target.is_some();
            sqlx::query(
                "INSERT INTO benefit_survey_participation(survey_id,pseudo_id,started_at)
                 VALUES($1,$2,CASE WHEN $3 THEN now() END)
                 ON CONFLICT (survey_id,pseudo_id) DO UPDATE SET
                 started_at=COALESCE(benefit_survey_participation.started_at,EXCLUDED.started_at)",
            )
            .bind(id)
            .bind(pseudo)
            .bind(start)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        "dismiss" => {
            sqlx::query(
                "UPDATE benefit_survey_participation SET dismissed_at=coalesce(dismissed_at,now())
                  WHERE survey_id=$1 AND pseudo_id=$2 AND started_at IS NOT NULL",
            )
            .bind(id)
            .bind(pseudo)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        "complete" => {
            let answers = campaign
                .payload
                .answers(data.choices.as_deref().unwrap_or_default())
                .ok_or_else(|| invalid("문항별 선택을 확인해 주세요."))?;
            // A missed impression/start request must not discard an explicit answer.
            sqlx::query(
                "INSERT INTO benefit_survey_participation(survey_id,pseudo_id,started_at,completed_at,choices)
                 VALUES($1,$2,now(),now(),$3)
                 ON CONFLICT (survey_id,pseudo_id) DO UPDATE SET
                   started_at=coalesce(benefit_survey_participation.started_at,now()),
                   completed_at=now(),choices=EXCLUDED.choices WHERE benefit_survey_participation.completed_at IS NULL")
                .bind(id).bind(pseudo).bind(answers).execute(&mut *tx).await.map_err(db)?;
        }
        _ => return Err(invalid("처리할 수 없는 응답이에요.")),
    }
    tx.commit().await.map_err(db)?;
    Ok(Json(json!({"completed":complete})))
}

pub async fn list(_admin: AdminUser, State(pool): State<PgPool>) -> Response {
    let items = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('id',id,'family',family_id,'version',version,'revision',revision,
          'state',state,'starts',starts,'ends',ends,'surface',surface,'payload',payload)
         FROM benefit_surveys WHERE state <> 'discarded' ORDER BY updated_at DESC, id DESC LIMIT 100")
        .fetch_all(&pool).await.map_err(db)?;
    Ok(Json(
        json!({"items": items, "interest_enabled": interest_enabled()}),
    ))
}

pub async fn report(
    _admin: AdminUser,
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> Response {
    // One snapshot includes zero-answer questions. A recorded path only
    // visits a question once, so its total is a distinct participant count.
    #[derive(sqlx::FromRow)]
    struct Row {
        seen: i64,
        started: i64,
        completed: i64,
        dismissed: i64,
        answered: i64,
        options: Vec<i64>,
    }
    let rows = sqlx::query_as::<_, Row>(
        "WITH entries AS (
           SELECT started_at, dismissed_at, completed_at, choices
           FROM benefit_survey_participation WHERE survey_id=$1
         ), totals AS (
           SELECT count(*) AS seen, count(started_at) AS started, count(completed_at) AS completed,
                  count(dismissed_at) FILTER (WHERE completed_at IS NULL) AS dismissed
           FROM entries
         ), counts AS (
           SELECT choice::int / 4 AS question, count(*) AS answered,
                  ARRAY[count(*) FILTER (WHERE choice % 4 = 0),
                        count(*) FILTER (WHERE choice % 4 = 1),
                        count(*) FILTER (WHERE choice % 4 = 2),
                        count(*) FILTER (WHERE choice % 4 = 3)] AS options
           FROM entries, unnest(choices) choice GROUP BY 1
         )
         SELECT totals.*, coalesce(answered,0) AS answered,
                coalesce(options,ARRAY[0,0,0,0]::bigint[]) AS options
         FROM benefit_surveys s CROSS JOIN totals
         CROSS JOIN LATERAL generate_series(0,jsonb_array_length(s.payload->'questions')-1) q
         LEFT JOIN counts ON counts.question=q WHERE s.id=$1 AND s.state <> 'discarded' ORDER BY q",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .map_err(db)?;
    let first = rows
        .first()
        .ok_or_else(|| (StatusCode::NOT_FOUND, Json(json!({"error":"설문 없음"}))))?;
    Ok(Json(json!({
        "seen": published(first.seen),
        "started": published(first.started),
        "completed": published(first.completed),
        "dismissed": published(first.dismissed),
        "questions": rows.iter().map(|row| json!({
            "answered": published(row.answered),
            "options": row.options.iter().copied().map(published).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })))
}
