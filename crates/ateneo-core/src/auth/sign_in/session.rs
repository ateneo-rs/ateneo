// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::IpAddr;
use std::time::Duration;

use serde_json::json;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use subtle::ConstantTimeEq;

use super::challenge;
use super::token::Token;
use crate::audit::{self, Actor, Entry};
use crate::auth::AuthError;
use crate::auth::mfa;
use crate::db::{BATCH, delete_in_batches};

pub const IDLE_TIMEOUT: Duration = Duration::from_mins(30);
pub const SENSITIVE_IDLE_TIMEOUT: Duration = Duration::from_mins(15);
pub const MAX_AGE: Duration = Duration::from_hours(12);
pub const TOUCH_INTERVAL: Duration = Duration::from_secs(60);
pub const REAUTH_WINDOW: Duration = Duration::from_mins(5);
pub const RETENTION: Duration = Duration::from_hours(90 * 24);
pub const MAX_PER_ACCOUNT: usize = 5;
pub const USER_AGENT_MAX_CHARS: usize = 256;

const LOCK_USER_SQL: &str = "SELECT id FROM users WHERE id = $1 FOR UPDATE";

const EXPIRE_USER_SQL: &str = "UPDATE sessions SET revoked_at = $2, revoke_reason = 'expired' \
     WHERE user_id = $1 AND revoked_at IS NULL \
       AND (expires_at <= $2 OR last_seen_at <= $3)";

const OPEN_SQL: &str = "SELECT id FROM sessions \
     WHERE user_id = $1 AND revoked_at IS NULL \
     ORDER BY created_at, id";

const REVOKE_ONE_SQL: &str = "UPDATE sessions SET revoked_at = $2, revoke_reason = $3 \
     WHERE id = $1 AND revoked_at IS NULL";

const INSERT_SQL: &str = "INSERT INTO sessions \
     (token_hash, user_id, created_at, authenticated_at, last_seen_at, expires_at, mfa, ip, user_agent) \
     VALUES ($1, $2, $3, $3, $3, $4, $5, $6::inet, $7) RETURNING id";

const FIND_SQL: &str = "SELECT s.id, s.token_hash, s.user_id, s.mfa, s.created_at, \
            s.authenticated_at, s.last_seen_at, s.expires_at, u.status \
     FROM sessions s JOIN users u ON u.id = s.user_id \
     WHERE s.token_hash = $1 AND s.revoked_at IS NULL";

const TOUCH_SQL: &str = "UPDATE sessions SET last_seen_at = $2 \
     WHERE id = $1 AND revoked_at IS NULL AND last_seen_at <= $3";

const LOGOUT_SQL: &str = "UPDATE sessions SET revoked_at = $2, revoke_reason = 'logout' \
     WHERE token_hash = $1 AND revoked_at IS NULL RETURNING id, user_id";

const REVOKE_OTHERS_SQL: &str = "UPDATE sessions SET revoked_at = $3, revoke_reason = $4 \
     WHERE user_id = $1 AND id <> $2 AND revoked_at IS NULL";

const REVOKE_ALL_SQL: &str = "UPDATE sessions SET revoked_at = $2, revoke_reason = $3 \
     WHERE user_id = $1 AND revoked_at IS NULL";

const PURGE_SESSIONS_SQL: &str = "DELETE FROM sessions \
     WHERE least(revoked_at, expires_at, last_seen_at + make_interval(secs => $2)) < $1";

const PURGE_ATTEMPTS_SQL: &str = "DELETE FROM login_attempts WHERE occurred_at < $1";

const PURGE_SESSIONS_BATCH_SQL: &str = "DELETE FROM sessions \
     WHERE id = ANY(ARRAY( \
         SELECT id FROM sessions \
         WHERE least(revoked_at, expires_at, last_seen_at + make_interval(secs => $2)) < $1 \
         LIMIT $3 \
         FOR UPDATE SKIP LOCKED \
     ))";

const PURGE_ATTEMPTS_BATCH_SQL: &str = "DELETE FROM login_attempts \
     WHERE id = ANY(ARRAY( \
         SELECT id FROM login_attempts \
         WHERE occurred_at < $1 \
         ORDER BY occurred_at \
         LIMIT $2 \
         FOR UPDATE SKIP LOCKED \
     ))";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevokeReason {
    Logout,
    Expired,
    Replaced,
    Oldest,
    Disabled,
    Password,
    TwoFactor,
    Admin,
    Reset,
}

impl RevokeReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Logout => "logout",
            Self::Expired => "expired",
            Self::Replaced => "replaced",
            Self::Oldest => "oldest",
            Self::Disabled => "disabled",
            Self::Password => "password",
            Self::TwoFactor => "two_factor",
            Self::Admin => "admin",
            Self::Reset => "reset",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Client<'a> {
    pub ip: Option<IpAddr>,
    pub user_agent: Option<&'a str>,
}

#[derive(Debug)]
pub struct NewSession {
    pub id: Uuid,
    pub token: Token,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
    pub mfa: bool,
    pub created_at: OffsetDateTime,
    pub authenticated_at: OffsetDateTime,
    pub last_seen_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    pub idle_timeout: Duration,
}

impl Session {
    pub fn recently_authenticated(&self, now: OffsetDateTime) -> bool {
        now <= self.authenticated_at + REAUTH_WINDOW
    }

    fn expired(&self, now: OffsetDateTime) -> bool {
        now >= self.expires_at || now >= self.last_seen_at + self.idle_timeout
    }
}

pub async fn idle_timeout<'e>(
    executor: impl PgExecutor<'e>,
    user_id: Uuid,
) -> sqlx::Result<Duration> {
    Ok(if mfa::is_sensitive(executor, user_id).await? {
        SENSITIVE_IDLE_TIMEOUT
    } else {
        IDLE_TIMEOUT
    })
}

pub(crate) async fn expire_idle<'e>(
    executor: impl PgExecutor<'e>,
    user_id: Uuid,
    idle: Duration,
    now: OffsetDateTime,
) -> sqlx::Result<u64> {
    let done = sqlx::query(EXPIRE_USER_SQL)
        .bind(user_id)
        .bind(now)
        .bind(now - idle)
        .execute(executor)
        .await?;
    Ok(done.rows_affected())
}

type FoundRow = (
    Uuid,
    Vec<u8>,
    Uuid,
    bool,
    OffsetDateTime,
    OffsetDateTime,
    OffsetDateTime,
    OffsetDateTime,
    String,
);

pub async fn create(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    mfa: bool,
    client: Client<'_>,
    now: OffsetDateTime,
) -> Result<NewSession, AuthError> {
    sqlx::query(LOCK_USER_SQL)
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    let idle = idle_timeout(&mut **tx, user_id).await?;
    expire_idle(&mut **tx, user_id, idle, now).await?;
    let open: Vec<Uuid> = sqlx::query_scalar(OPEN_SQL)
        .bind(user_id)
        .fetch_all(&mut **tx)
        .await?;
    let excess = open.len().saturating_sub(MAX_PER_ACCOUNT - 1);
    let user = user_id.to_string();
    for closed in open.iter().take(excess) {
        sqlx::query(REVOKE_ONE_SQL)
            .bind(closed)
            .bind(now)
            .bind(RevokeReason::Oldest.as_str())
            .execute(&mut **tx)
            .await?;
        audit::record(
            &mut **tx,
            &Entry::new(Actor::User(user_id), audit::SESSION_CLOSED_OLDEST)
                .target("user", &user)
                .details(json!({ "closed_session_id": closed.to_string() }))
                .ip(client.ip),
        )
        .await?;
    }

    let token = Token::generate()?;
    let user_agent = client
        .user_agent
        .map(|agent| agent.chars().take(USER_AGENT_MAX_CHARS).collect::<String>());
    let id: Uuid = sqlx::query_scalar(INSERT_SQL)
        .bind(&token.hash()[..])
        .bind(user_id)
        .bind(now)
        .bind(now + MAX_AGE)
        .bind(mfa)
        .bind(client.ip.map(|ip| ip.to_string()))
        .bind(user_agent)
        .fetch_one(&mut **tx)
        .await?;
    Ok(NewSession { id, token })
}

pub async fn check(
    pool: &PgPool,
    token_text: &str,
    now: OffsetDateTime,
) -> Result<Option<Session>, AuthError> {
    let Some(token) = Token::parse(token_text) else {
        return Ok(None);
    };
    let hash = token.hash();
    let row: Option<FoundRow> = sqlx::query_as(FIND_SQL)
        .bind(&hash[..])
        .fetch_optional(pool)
        .await?;
    let Some((
        id,
        stored_hash,
        user_id,
        mfa,
        created_at,
        authenticated_at,
        last_seen_at,
        expires_at,
        status,
    )) = row
    else {
        return Ok(None);
    };
    if !bool::from(stored_hash.as_slice().ct_eq(&hash[..])) {
        return Ok(None);
    }
    let mut session = Session {
        id,
        user_id,
        mfa,
        created_at,
        authenticated_at,
        last_seen_at,
        expires_at,
        idle_timeout: idle_timeout(pool, user_id).await?,
    };
    if session.expired(now) {
        sqlx::query(REVOKE_ONE_SQL)
            .bind(id)
            .bind(now)
            .bind(RevokeReason::Expired.as_str())
            .execute(pool)
            .await?;
        return Ok(None);
    }
    if status != "active" {
        return Ok(None);
    }
    let touched = sqlx::query(TOUCH_SQL)
        .bind(id)
        .bind(now)
        .bind(now - TOUCH_INTERVAL)
        .execute(pool)
        .await?;
    if touched.rows_affected() > 0 {
        session.last_seen_at = now;
    }
    Ok(Some(session))
}

pub async fn logout(
    pool: &PgPool,
    token_text: &str,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<bool, AuthError> {
    let Some(token) = Token::parse(token_text) else {
        return Ok(false);
    };
    let mut tx = pool.begin().await?;
    let closed: Option<(Uuid, Uuid)> = sqlx::query_as(LOGOUT_SQL)
        .bind(&token.hash()[..])
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
    let Some((session_id, user_id)) = closed else {
        return Ok(false);
    };
    let user = user_id.to_string();
    audit::record(
        &mut *tx,
        &Entry::new(Actor::User(user_id), audit::LOGOUT)
            .target("user", &user)
            .details(json!({ "session_id": session_id.to_string() }))
            .ip(ip),
    )
    .await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn replace(
    tx: &mut Transaction<'_, Postgres>,
    current: &Session,
    client: Client<'_>,
    now: OffsetDateTime,
) -> Result<NewSession, AuthError> {
    sqlx::query(REVOKE_ONE_SQL)
        .bind(current.id)
        .bind(now)
        .bind(RevokeReason::Replaced.as_str())
        .execute(&mut **tx)
        .await?;
    create(tx, current.user_id, current.mfa, client, now).await
}

pub async fn revoke_others<'e>(
    executor: impl PgExecutor<'e>,
    current: &Session,
    reason: RevokeReason,
    now: OffsetDateTime,
) -> sqlx::Result<u64> {
    let done = sqlx::query(REVOKE_OTHERS_SQL)
        .bind(current.user_id)
        .bind(current.id)
        .bind(now)
        .bind(reason.as_str())
        .execute(executor)
        .await?;
    Ok(done.rows_affected())
}

pub async fn revoke_all(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    reason: RevokeReason,
    now: OffsetDateTime,
) -> sqlx::Result<u64> {
    let done = sqlx::query(REVOKE_ALL_SQL)
        .bind(user_id)
        .bind(now)
        .bind(reason.as_str())
        .execute(&mut **tx)
        .await?;
    Ok(done.rows_affected())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Purged {
    pub sessions: u64,
    pub attempts: u64,
    pub challenges: u64,
}

pub async fn purge(
    tx: &mut Transaction<'_, Postgres>,
    now: OffsetDateTime,
) -> sqlx::Result<Purged> {
    let cutoff = now - RETENTION;
    let sessions = sqlx::query(PURGE_SESSIONS_SQL)
        .bind(cutoff)
        .bind(IDLE_TIMEOUT.as_secs_f64())
        .execute(&mut **tx)
        .await?;
    let attempts = sqlx::query(PURGE_ATTEMPTS_SQL)
        .bind(cutoff)
        .execute(&mut **tx)
        .await?;
    let challenges = challenge::purge(&mut **tx, now).await?;
    Ok(Purged {
        sessions: sessions.rows_affected(),
        attempts: attempts.rows_affected(),
        challenges,
    })
}

pub async fn purge_in_batches(pool: &PgPool, now: OffsetDateTime) -> sqlx::Result<Purged> {
    let cutoff = now - RETENTION;
    let sessions = delete_in_batches(pool, || {
        sqlx::query(PURGE_SESSIONS_BATCH_SQL)
            .bind(cutoff)
            .bind(IDLE_TIMEOUT.as_secs_f64())
            .bind(i64::from(BATCH))
    })
    .await?;
    let attempts = delete_in_batches(pool, || {
        sqlx::query(PURGE_ATTEMPTS_BATCH_SQL)
            .bind(cutoff)
            .bind(i64::from(BATCH))
    })
    .await?;
    let challenges = challenge::purge_in_batches(pool, now).await?;
    Ok(Purged {
        sessions,
        attempts,
        challenges,
    })
}
