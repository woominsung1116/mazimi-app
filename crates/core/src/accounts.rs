//! 회원 탈퇴's deletion, shared by the API (`DELETE /api/v1/auth/me`) and the
//! worker's cleanup of new accounts that never agreed to the required terms
//! (`mazimi_worker::privacy_retention`).

use uuid::Uuid;

/// Deletes the account. Every personal row goes with it in this one
/// statement (ON DELETE CASCADE from `users`). The API revokes an Apple
/// grant before this when the app sends a fresh authorization code.
pub async fn delete_account<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    user_id: Uuid,
) -> sqlx::Result<bool> {
    let deleted = sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user_id)
        .execute(executor)
        .await?
        .rows_affected();
    Ok(deleted == 1)
}
