//! 회원 탈퇴's deletion, shared by the API (`DELETE /api/v1/auth/me`) and the
//! worker's cleanup of new accounts that never agreed to the required terms
//! (`mazimi_worker::privacy_retention`).

use uuid::Uuid;

/// Deletes the account. Every personal row goes with it in this one
/// statement (ON DELETE CASCADE from `users`). The API revokes an Apple
/// grant before this when the app sends a fresh authorization code.
///
/// The same statement leaves two rows behind: the account number in
/// `account_deletions`, so a restore from an older backup deletes the account
/// again, and, for a Kakao account, its Kakao member number in
/// `kakao_unlink_jobs`, which the worker unlinks at Kakao
/// (`mazimi_worker::kakao_unlink`). Kakao is never asked here, so it cannot
/// hold up a deletion.
pub async fn delete_account<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    user_id: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "WITH gone AS (
             DELETE FROM users WHERE id = $1 RETURNING id, auth_provider, auth_provider_id
         ), noted AS (
             INSERT INTO account_deletions (user_id) SELECT id FROM gone
             ON CONFLICT (user_id) DO UPDATE SET deleted_at = now()
         ), unlink AS (
             INSERT INTO kakao_unlink_jobs (kakao_id)
             SELECT auth_provider_id FROM gone
              WHERE auth_provider = 'kakao' AND auth_provider_id ~ '^[0-9]{1,19}$'
             ON CONFLICT (kakao_id) DO UPDATE
                 SET requested_at = now(), attempts = 0, next_attempt_at = now()
         )
         SELECT EXISTS (SELECT 1 FROM gone)",
    )
    .bind(user_id)
    .fetch_one(executor)
    .await
}
