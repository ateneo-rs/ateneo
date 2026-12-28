// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Duration;

use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgExecutor, PgPool};

use super::token::{SecretToken, TokenKind};
use crate::auth::AuthError;
use crate::db::{BATCH, delete_in_batches};

pub const LIFETIME: Duration = Duration::from_mins(5);
pub const MAX_FAILURES: i16 = 5;

const INSERT_SQL: &str = "INSERT INTO login_challenges \
     (token_hash, user_id, network, created_at, expires_at) \
     VALUES ($1, $2, $3::cidr, $4, $5)";

const FIND_SQL: &str = "SELECT user_id FROM login_challenges \
     WHERE token_hash = $1 AND expires_at > $2 \
       AND network IS NOT DISTINCT FROM $3::cidr";

const LOCK_SQL: &str = "SELECT failures FROM login_challenges WHERE token_hash = $1 FOR UPDATE";

const COUNT_FAILURE_SQL: &str =
    "UPDATE login_challenges SET failures = failures + 1 WHERE token_hash = $1";

const DELETE_SQL: &str = "DELETE FROM login_challenges WHERE token_hash = $1";

const DELETE_FOR_USER_SQL: &str = "DELETE FROM login_challenges WHERE user_id = $1";

const PURGE_SQL: &str = "DELETE FROM login_challenges WHERE expires_at <= $1";

const PURGE_BATCH_SQL: &str = "DELETE FROM login_challenges \
     WHERE token_hash = ANY(ARRAY( \
         SELECT token_hash FROM login_challenges \
         WHERE expires_at <= $1 \
         ORDER BY expires_at \
         LIMIT $2 \
         FOR UPDATE SKIP LOCKED \
     ))";

pub enum ChallengeKind {}

impl TokenKind for ChallengeKind {
    const NAME: &'static str = "ChallengeToken";
}

pub type ChallengeToken = SecretToken<ChallengeKind>;

pub async fn create<'e>(
    executor: impl PgExecutor<'e>,
    user_id: Uuid,
    network: Option<&str>,
    now: OffsetDateTime,
) -> Result<ChallengeToken, AuthError> {
    let lifetime = LIFETIME.try_into().map_err(|_| AuthError::Clock)?;
    let expires_at = now.checked_add(lifetime).ok_or(AuthError::Clock)?;
    let token = ChallengeToken::generate()?;
    sqlx::query(INSERT_SQL)
        .bind(&token.hash()[..])
        .bind(user_id)
        .bind(network)
        .bind(now)
        .bind(expires_at)
        .execute(executor)
        .await?;
    Ok(token)
}

pub async fn find<'e>(
    executor: impl PgExecutor<'e>,
    token: &ChallengeToken,
    network: Option<&str>,
    now: OffsetDateTime,
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(FIND_SQL)
        .bind(&token.hash()[..])
        .bind(now)
        .bind(network)
        .fetch_optional(executor)
        .await
}

pub async fn fail(pool: &PgPool, token: &ChallengeToken) -> sqlx::Result<()> {
    let hash = token.hash();
    let mut tx = pool.begin().await?;
    let failures: Option<i16> = sqlx::query_scalar(LOCK_SQL)
        .bind(&hash[..])
        .fetch_optional(&mut *tx)
        .await?;
    let Some(failures) = failures else {
        tx.commit().await?;
        return Ok(());
    };
    if failures.saturating_add(1) >= MAX_FAILURES {
        sqlx::query(DELETE_SQL)
            .bind(&hash[..])
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(COUNT_FAILURE_SQL)
            .bind(&hash[..])
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

pub async fn delete<'e>(
    executor: impl PgExecutor<'e>,
    token: &ChallengeToken,
) -> sqlx::Result<bool> {
    let done = sqlx::query(DELETE_SQL)
        .bind(&token.hash()[..])
        .execute(executor)
        .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn delete_for_user<'e>(
    executor: impl PgExecutor<'e>,
    user_id: Uuid,
) -> sqlx::Result<u64> {
    let done = sqlx::query(DELETE_FOR_USER_SQL)
        .bind(user_id)
        .execute(executor)
        .await?;
    Ok(done.rows_affected())
}

pub async fn purge<'e>(executor: impl PgExecutor<'e>, now: OffsetDateTime) -> sqlx::Result<u64> {
    let done = sqlx::query(PURGE_SQL).bind(now).execute(executor).await?;
    Ok(done.rows_affected())
}

pub(super) async fn purge_in_batches(pool: &PgPool, now: OffsetDateTime) -> sqlx::Result<u64> {
    delete_in_batches(pool, || {
        sqlx::query(PURGE_BATCH_SQL)
            .bind(now)
            .bind(i64::from(BATCH))
    })
    .await
}
