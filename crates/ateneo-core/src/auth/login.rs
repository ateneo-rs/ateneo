// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::IpAddr;
use std::time::Duration;

use serde_json::json;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgExecutor, PgPool};

use super::AuthError;
use super::hashing::{self, Verification};
use super::keys::{LoginEmailKey, normalize_email};
use super::policy;
use super::session::{self, Client, NewSession};
use super::throttle::{self, Scope};
use crate::audit::{self, Actor, Entry};

pub const FACTOR_PASSWORD: &str = "password";

const OVERLONG_STAND_IN: &str = "ateneo overlong password stand-in";

const LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1)";

const INSERT_ATTEMPT_SQL: &str = "INSERT INTO login_attempts \
     (occurred_at, email_hash, user_id, ip, success, factor, reason) \
     VALUES ($1, $2, $3, $4::inet, $5, $6, $7) RETURNING id";

const FINISH_ATTEMPT_SQL: &str = "UPDATE login_attempts \
     SET user_id = $2, success = $3, reason = $4 WHERE id = $1";

const FIND_ACCOUNT_SQL: &str = "SELECT u.id, u.kind, u.status, u.password_hash \
     FROM user_emails e JOIN users u ON u.id = e.user_id \
     WHERE lower(e.email) = lower($1)";

const REHASH_SQL: &str = "UPDATE users SET password_hash = $2, updated_at = $3 WHERE id = $1";

const HAS_TOTP_SQL: &str = "SELECT EXISTS ( \
         SELECT 1 FROM user_totp WHERE user_id = $1 AND confirmed_at IS NOT NULL \
     )";

const PRIMARY_EMAIL_SQL: &str = "SELECT email FROM user_emails WHERE user_id = $1 AND is_primary";

#[derive(Debug)]
pub enum LoginOutcome {
    Success(NewSession),
    SecondFactorRequired { user_id: Uuid },
    Failure,
    Throttled { retry_after: Duration },
}

#[derive(Debug)]
pub enum ReauthOutcome {
    Renewed(NewSession),
    InvalidSession,
    Failure,
    Throttled { retry_after: Duration },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureReason {
    UnknownEmail,
    NotStaff,
    NoPassword,
    BadPassword,
    Disabled,
}

impl FailureReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownEmail => "unknown_email",
            Self::NotStaff => "not_staff",
            Self::NoPassword => "no_password",
            Self::BadPassword => "bad_password",
            Self::Disabled => "disabled",
        }
    }
}

enum Checked {
    Throttled(Duration),
    Rejected,
    Accepted {
        attempt_id: i64,
        user_id: Uuid,
        rehashed: bool,
    },
}

struct Account {
    id: Uuid,
    kind: String,
    status: String,
    password_hash: Option<String>,
}

pub async fn login(
    pool: &PgPool,
    key: &LoginEmailKey,
    email: &str,
    password: &str,
    client: Client<'_>,
    now: OffsetDateTime,
) -> Result<LoginOutcome, AuthError> {
    let (attempt_id, user_id, rehashed) =
        match check_password(pool, key, email, password, client.ip, now).await? {
            Checked::Throttled(retry_after) => return Ok(LoginOutcome::Throttled { retry_after }),
            Checked::Rejected => return Ok(LoginOutcome::Failure),
            Checked::Accepted {
                attempt_id,
                user_id,
                rehashed,
            } => (attempt_id, user_id, rehashed),
        };

    let has_totp: bool = sqlx::query_scalar(HAS_TOTP_SQL)
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    if has_totp {
        finish_attempt(
            pool,
            attempt_id,
            Some(user_id),
            false,
            Some("second_factor"),
        )
        .await?;
        return Ok(LoginOutcome::SecondFactorRequired { user_id });
    }

    let mut tx = pool.begin().await?;
    finish_attempt(&mut *tx, attempt_id, Some(user_id), true, None).await?;
    let new = session::create(&mut tx, user_id, false, client, now).await?;
    record_success(&mut tx, user_id, new.id, rehashed, false, client.ip).await?;
    session::purge(&mut tx, now).await?;
    tx.commit().await?;
    Ok(LoginOutcome::Success(new))
}

pub async fn reauthenticate(
    pool: &PgPool,
    key: &LoginEmailKey,
    token_text: &str,
    password: &str,
    client: Client<'_>,
    now: OffsetDateTime,
) -> Result<ReauthOutcome, AuthError> {
    let Some(current) = session::check(pool, token_text, now).await? else {
        return Ok(ReauthOutcome::InvalidSession);
    };
    let email: Option<String> = sqlx::query_scalar(PRIMARY_EMAIL_SQL)
        .bind(current.user_id)
        .fetch_optional(pool)
        .await?;
    let Some(email) = email else {
        return Ok(ReauthOutcome::InvalidSession);
    };

    let (attempt_id, rehashed) =
        match check_password(pool, key, &email, password, client.ip, now).await? {
            Checked::Throttled(retry_after) => return Ok(ReauthOutcome::Throttled { retry_after }),
            Checked::Rejected => return Ok(ReauthOutcome::Failure),
            Checked::Accepted {
                attempt_id,
                user_id,
                rehashed,
            } if user_id == current.user_id => (attempt_id, rehashed),
            Checked::Accepted { .. } => return Ok(ReauthOutcome::Failure),
        };

    let mut tx = pool.begin().await?;
    finish_attempt(&mut *tx, attempt_id, Some(current.user_id), true, None).await?;
    let new = session::replace(&mut tx, &current, client, now).await?;
    record_success(&mut tx, current.user_id, new.id, rehashed, true, client.ip).await?;
    tx.commit().await?;
    Ok(ReauthOutcome::Renewed(new))
}

async fn check_password(
    pool: &PgPool,
    key: &LoginEmailKey,
    email: &str,
    password: &str,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<Checked, AuthError> {
    let email = normalize_email(email);
    let email_hash = key.email_hash(&email);
    let network = ip.map(throttle::network);

    let mut tx = pool.begin().await?;
    sqlx::query(LOCK_SQL)
        .bind(lock_key(&email_hash))
        .execute(&mut *tx)
        .await?;
    let counts = throttle::counts(&mut tx, &email_hash, network.as_deref(), now).await?;
    if let Some(wait) = counts.wait(now) {
        if !throttle::rejection_recorded(&mut tx, &email_hash, network.as_deref(), &wait).await? {
            insert_attempt(&mut *tx, &email_hash, ip, Some("throttled"), now).await?;
        }
        tx.commit().await?;
        return Ok(Checked::Throttled(wait.retry_after(now)));
    }
    let attempt_id = insert_attempt(&mut *tx, &email_hash, ip, Some("pending"), now).await?;
    tx.commit().await?;

    let account: Option<(Uuid, String, String, Option<String>)> = sqlx::query_as(FIND_ACCOUNT_SQL)
        .bind(&email)
        .fetch_optional(pool)
        .await?;
    let account = account.map(|(id, kind, status, password_hash)| Account {
        id,
        kind,
        status,
        password_hash,
    });
    let stored = account
        .as_ref()
        .filter(|account| account.kind == "staff")
        .and_then(|account| account.password_hash.as_deref());
    let overlong = policy::too_long(password);
    let verification = if overlong {
        hashing::verify(OVERLONG_STAND_IN, None).await?
    } else {
        hashing::verify(password, stored).await?
    };

    let reason = match (&account, verification) {
        (None, _) => FailureReason::UnknownEmail,
        (Some(account), _) if account.kind != "staff" => FailureReason::NotStaff,
        (Some(account), Verification::Invalid) if account.password_hash.is_none() => {
            FailureReason::NoPassword
        }
        (Some(_), _) if overlong => FailureReason::BadPassword,
        (Some(_), Verification::Invalid) => FailureReason::BadPassword,
        (Some(account), Verification::Verified { .. }) if account.status != "active" => {
            FailureReason::Disabled
        }
        (Some(account), Verification::Verified { needs_rehash }) => {
            if needs_rehash {
                let fresh = hashing::hash(password).await?;
                sqlx::query(REHASH_SQL)
                    .bind(account.id)
                    .bind(fresh)
                    .bind(now)
                    .execute(pool)
                    .await?;
            }
            return Ok(Checked::Accepted {
                attempt_id,
                user_id: account.id,
                rehashed: needs_rehash,
            });
        }
    };

    let user_id = account.as_ref().map(|account| account.id);
    record_failure(
        pool,
        attempt_id,
        user_id,
        reason,
        &email_hash,
        network.as_deref(),
        ip,
        now,
    )
    .await?;
    Ok(Checked::Rejected)
}

#[allow(clippy::too_many_arguments)]
async fn record_failure(
    pool: &PgPool,
    attempt_id: i64,
    user_id: Option<Uuid>,
    reason: FailureReason,
    email_hash: &[u8; 32],
    network: Option<&str>,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<(), AuthError> {
    let mut tx = pool.begin().await?;
    sqlx::query(LOCK_SQL)
        .bind(lock_key(email_hash))
        .execute(&mut *tx)
        .await?;
    finish_attempt(&mut *tx, attempt_id, user_id, false, Some(reason.as_str())).await?;
    let counts = throttle::counts(&mut tx, email_hash, network, now).await?;
    let user = user_id.map(|id| id.to_string());
    for (scope, wait) in counts.started(now) {
        let entry = Entry::new(Actor::System, audit::THROTTLED)
            .details(json!({
                "scope": scope.as_str(),
                "retry_after_seconds": wait.as_secs(),
            }))
            .ip(ip);
        let entry = match (&user, scope) {
            (Some(user), _) => entry.target("user", user),
            (None, Scope::Ip) => entry,
            (None, Scope::AccountIp | Scope::Account) => continue,
        };
        audit::record(&mut *tx, &entry).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn record_success(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: Uuid,
    session_id: Uuid,
    rehashed: bool,
    reauth: bool,
    ip: Option<IpAddr>,
) -> sqlx::Result<i64> {
    let user = user_id.to_string();
    audit::record(
        &mut **tx,
        &Entry::new(Actor::User(user_id), audit::LOGIN_SUCCESS)
            .target("user", &user)
            .details(json!({
                "factor": FACTOR_PASSWORD,
                "session_id": session_id.to_string(),
                "rehashed": rehashed,
                "reauth": reauth,
            }))
            .ip(ip),
    )
    .await
}

async fn insert_attempt<'e>(
    executor: impl PgExecutor<'e>,
    email_hash: &[u8; 32],
    ip: Option<IpAddr>,
    reason: Option<&str>,
    now: OffsetDateTime,
) -> sqlx::Result<i64> {
    sqlx::query_scalar(INSERT_ATTEMPT_SQL)
        .bind(now)
        .bind(&email_hash[..])
        .bind(None::<Uuid>)
        .bind(ip.map(|ip| ip.to_string()))
        .bind(false)
        .bind(FACTOR_PASSWORD)
        .bind(reason)
        .fetch_one(executor)
        .await
}

async fn finish_attempt<'e>(
    executor: impl PgExecutor<'e>,
    attempt_id: i64,
    user_id: Option<Uuid>,
    success: bool,
    reason: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(FINISH_ATTEMPT_SQL)
        .bind(attempt_id)
        .bind(user_id)
        .bind(success)
        .bind(reason)
        .execute(executor)
        .await?;
    Ok(())
}

fn lock_key(email_hash: &[u8; 32]) -> i64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&email_hash[..8]);
    i64::from_be_bytes(bytes)
}
