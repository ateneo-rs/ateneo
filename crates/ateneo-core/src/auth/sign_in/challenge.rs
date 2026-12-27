// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;

use base64ct::{Base64UrlUnpadded, Encoding};
use sha2::{Digest, Sha256};
use sqlx::types::Uuid;
use std::time::Duration;

use sqlx::types::time::OffsetDateTime;
use sqlx::{PgExecutor, PgPool};
use zeroize::Zeroizing;

use crate::auth::AuthError;
use crate::auth::keys::REDACTED;

pub const LIFETIME: Duration = Duration::from_mins(5);
pub const MAX_FAILURES: i16 = 5;
const TOKEN_BYTES: usize = 32;
const TOKEN_TEXT_LEN: usize = 43;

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

pub struct ChallengeToken(Zeroizing<[u8; TOKEN_BYTES]>);

impl ChallengeToken {
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = Zeroizing::new([0u8; TOKEN_BYTES]);
        getrandom::fill(bytes.as_mut_slice())?;
        Ok(Self(bytes))
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != TOKEN_TEXT_LEN {
            return None;
        }
        let mut bytes = Zeroizing::new([0u8; TOKEN_BYTES]);
        let decoded = Base64UrlUnpadded::decode(text, bytes.as_mut_slice()).ok()?;
        if decoded.len() != TOKEN_BYTES {
            return None;
        }
        Some(Self(bytes))
    }

    pub fn to_text(&self) -> Zeroizing<String> {
        Zeroizing::new(Base64UrlUnpadded::encode_string(self.0.as_slice()))
    }

    pub fn hash(&self) -> [u8; 32] {
        Sha256::digest(self.0.as_slice()).into()
    }
}

impl fmt::Debug for ChallengeToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(_) = self;
        write!(f, "ChallengeToken({REDACTED})")
    }
}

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
