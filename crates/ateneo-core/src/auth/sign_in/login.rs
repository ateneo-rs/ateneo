// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::IpAddr;
use std::time::Duration;

use serde_json::json;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgConnection, PgExecutor, PgPool, Postgres, Transaction};

use super::challenge::{self, ChallengeToken};
use super::session::{self, Client, NewSession};
use super::throttle::{self, Scope};
use crate::audit::{self, Actor, Entry};
use crate::auth::AuthError;
use crate::auth::hashing::{self, Verification};
use crate::auth::keys::{EncryptionKey, LoginEmailKey, normalize_email};
use crate::auth::password::Password;
use crate::auth::policy;
use crate::auth::recovery::{self, RecoveryCode};
use crate::auth::seal::{self, SealError, SealedSeed};
use crate::auth::totp;

pub const FACTOR_PASSWORD: &str = "password";
pub const LOGIN_LOCK_NAMESPACE: i32 = 0x4154_4c47;

const OVERLONG_STAND_IN: &str = "ateneo overlong password stand-in";

const LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1, $2)";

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

const CHALLENGE_ACCOUNT_SQL: &str = "SELECT u.kind, u.status, e.email, EXISTS ( \
         SELECT 1 FROM user_totp t WHERE t.user_id = u.id AND t.confirmed_at IS NOT NULL \
     ) \
     FROM users u LEFT JOIN user_emails e ON e.user_id = u.id AND e.is_primary \
     WHERE u.id = $1";

const TOTP_SQL: &str = "SELECT secret_ciphertext, nonce, key_id, last_used_step \
     FROM user_totp WHERE user_id = $1 AND confirmed_at IS NOT NULL";

const RECOVERY_SQL: &str = "SELECT code_hash FROM user_recovery_codes \
     WHERE user_id = $1 AND slot = $2 AND used_at IS NULL";

const USE_STEP_SQL: &str = "UPDATE user_totp SET last_used_step = $2 \
     WHERE user_id = $1 AND confirmed_at IS NOT NULL \
       AND (last_used_step IS NULL OR last_used_step < $2)";

const USE_CODE_SQL: &str = "UPDATE user_recovery_codes SET used_at = $3 \
     WHERE user_id = $1 AND slot = $2 AND used_at IS NULL";

const REMAINING_SQL: &str =
    "SELECT count(*) FROM user_recovery_codes WHERE user_id = $1 AND used_at IS NULL";

#[derive(Debug)]
pub enum LoginOutcome {
    Success(NewSession),
    SecondFactorRequired { challenge: ChallengeToken },
    Failure,
    Throttled { retry_after: Duration },
}

#[derive(Debug)]
pub enum SecondStepOutcome {
    Success(NewSession),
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
pub enum Factor {
    Password,
    Totp,
    RecoveryCode,
}

impl Factor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => FACTOR_PASSWORD,
            Self::Totp => "totp",
            Self::RecoveryCode => "recovery_code",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureReason {
    UnknownEmail,
    NotStaff,
    NoPassword,
    BadPassword,
    Disabled,
    BadCode,
}

impl FailureReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownEmail => "unknown_email",
            Self::NotStaff => "not_staff",
            Self::NoPassword => "no_password",
            Self::BadPassword => "bad_password",
            Self::Disabled => "disabled",
            Self::BadCode => "bad_code",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UsedFactor {
    Totp { step: u64 },
    Recovery { slot: u8 },
}

impl UsedFactor {
    pub(crate) fn factor(self) -> Factor {
        match self {
            Self::Totp { .. } => Factor::Totp,
            Self::Recovery { .. } => Factor::RecoveryCode,
        }
    }
}

pub(crate) enum CodeCheck {
    Throttled(Duration),
    Rejected,
    Accepted { attempt_id: i64, used: UsedFactor },
}

type TotpRow = (Vec<u8>, Vec<u8>, i32, Option<i64>);

enum Started {
    Throttled(Duration),
    Pending(i64),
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
    password: &Password,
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
        let network = client.ip.map(throttle::network);
        let mut tx = pool.begin().await?;
        finish_attempt(
            &mut *tx,
            attempt_id,
            Some(user_id),
            false,
            Some("second_factor"),
        )
        .await?;
        let challenge = challenge::create(&mut *tx, user_id, network.as_deref(), now).await?;
        tx.commit().await?;
        return Ok(LoginOutcome::SecondFactorRequired { challenge });
    }

    let mut tx = pool.begin().await?;
    finish_attempt(&mut *tx, attempt_id, Some(user_id), true, None).await?;
    let new = session::create(&mut tx, user_id, false, client, now).await?;
    record_success(
        &mut tx,
        user_id,
        new.id,
        rehashed,
        false,
        Factor::Password,
        client.ip,
    )
    .await?;
    session::purge(&mut tx, now).await?;
    tx.commit().await?;
    Ok(LoginOutcome::Success(new))
}

pub async fn login_second_step(
    pool: &PgPool,
    key: &EncryptionKey,
    challenge_text: &str,
    code: &str,
    client: Client<'_>,
    now: OffsetDateTime,
) -> Result<SecondStepOutcome, AuthError> {
    let Some(challenge) = ChallengeToken::parse(challenge_text) else {
        return Ok(SecondStepOutcome::Failure);
    };
    let network = client.ip.map(throttle::network);
    let Some(user_id) = challenge::find(pool, &challenge, network.as_deref(), now).await? else {
        return Ok(SecondStepOutcome::Failure);
    };
    let account: Option<(String, String, Option<String>, bool)> =
        sqlx::query_as(CHALLENGE_ACCOUNT_SQL)
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    let email = match account {
        Some((kind, status, Some(email), true)) if kind == "staff" && status == "active" => email,
        _ => {
            challenge::delete(pool, &challenge).await?;
            return Ok(SecondStepOutcome::Failure);
        }
    };
    let email_hash = key.login_email_key().email_hash(&email);

    let (attempt_id, used) =
        match check_code(pool, key, user_id, &email_hash, code, client.ip, now).await? {
            CodeCheck::Throttled(retry_after) => {
                return Ok(SecondStepOutcome::Throttled { retry_after });
            }
            CodeCheck::Rejected => {
                challenge::fail(pool, &challenge).await?;
                return Ok(SecondStepOutcome::Failure);
            }
            CodeCheck::Accepted { attempt_id, used } => (attempt_id, used),
        };

    let mut tx = pool.begin().await?;
    let consumed = challenge::delete(&mut *tx, &challenge).await?
        && consume(&mut tx, user_id, used, now).await?;
    if !consumed {
        tx.rollback().await?;
        reject_code(pool, attempt_id, user_id, &email_hash, client.ip, now).await?;
        challenge::fail(pool, &challenge).await?;
        return Ok(SecondStepOutcome::Failure);
    }
    finish_attempt(&mut *tx, attempt_id, Some(user_id), true, None).await?;
    let new = session::create(&mut tx, user_id, true, client, now).await?;
    record_success(
        &mut tx,
        user_id,
        new.id,
        false,
        false,
        used.factor(),
        client.ip,
    )
    .await?;
    if let UsedFactor::Recovery { slot } = used {
        record_recovery_code_used(&mut tx, user_id, slot, client.ip).await?;
    }
    session::purge(&mut tx, now).await?;
    tx.commit().await?;
    Ok(SecondStepOutcome::Success(new))
}

pub async fn reauthenticate(
    pool: &PgPool,
    key: &LoginEmailKey,
    token_text: &str,
    password: &Password,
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

    #[expect(
        clippy::match_same_arms,
        reason = "the last arm must stay after the one that compares the account"
    )]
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
    record_success(
        &mut tx,
        current.user_id,
        new.id,
        rehashed,
        true,
        Factor::Password,
        client.ip,
    )
    .await?;
    tx.commit().await?;
    Ok(ReauthOutcome::Renewed(new))
}

pub(crate) async fn primary_email_hash(
    pool: &PgPool,
    key: &EncryptionKey,
    user_id: Uuid,
) -> Result<Option<[u8; 32]>, AuthError> {
    let email: Option<String> = sqlx::query_scalar(PRIMARY_EMAIL_SQL)
        .bind(user_id)
        .fetch_optional(pool)
        .await?;
    Ok(email.map(|email| key.login_email_key().email_hash(&email)))
}

pub(crate) async fn check_code(
    pool: &PgPool,
    key: &EncryptionKey,
    user_id: Uuid,
    email_hash: &[u8; 32],
    code: &str,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<CodeCheck, AuthError> {
    let recovery = RecoveryCode::parse(code);
    let factor = if recovery.is_some() {
        Factor::RecoveryCode
    } else {
        Factor::Totp
    };
    let network = ip.map(throttle::network);
    let attempt_id = match start_attempt(
        pool,
        email_hash,
        network.as_deref(),
        ip,
        Some(user_id),
        factor,
        now,
    )
    .await?
    {
        Started::Throttled(retry_after) => return Ok(CodeCheck::Throttled(retry_after)),
        Started::Pending(attempt_id) => attempt_id,
    };

    let used = match &recovery {
        Some(code) => verify_recovery_code(pool, user_id, code).await?,
        None => verify_totp(pool, key, user_id, code, now).await?,
    };
    if let Some(used) = used {
        Ok(CodeCheck::Accepted { attempt_id, used })
    } else {
        reject_code(pool, attempt_id, user_id, email_hash, ip, now).await?;
        Ok(CodeCheck::Rejected)
    }
}

pub(crate) async fn reject_code(
    pool: &PgPool,
    attempt_id: i64,
    user_id: Uuid,
    email_hash: &[u8; 32],
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<(), AuthError> {
    let network = ip.map(throttle::network);
    record_failure(
        pool,
        attempt_id,
        Some(user_id),
        FailureReason::BadCode,
        email_hash,
        network.as_deref(),
        ip,
        now,
    )
    .await
}

pub(crate) async fn finish_code(
    executor: impl PgExecutor<'_>,
    attempt_id: i64,
    user_id: Uuid,
) -> sqlx::Result<()> {
    finish_attempt(executor, attempt_id, Some(user_id), true, None).await
}

pub(crate) async fn consume(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    used: UsedFactor,
    now: OffsetDateTime,
) -> sqlx::Result<bool> {
    let done = match used {
        UsedFactor::Totp { step } => {
            let Ok(step) = i64::try_from(step) else {
                return Ok(false);
            };
            sqlx::query(USE_STEP_SQL)
                .bind(user_id)
                .bind(step)
                .execute(&mut **tx)
                .await?
        }
        UsedFactor::Recovery { slot } => {
            sqlx::query(USE_CODE_SQL)
                .bind(user_id)
                .bind(i16::from(slot))
                .bind(now)
                .execute(&mut **tx)
                .await?
        }
    };
    Ok(done.rows_affected() == 1)
}

async fn verify_totp(
    pool: &PgPool,
    key: &EncryptionKey,
    user_id: Uuid,
    code: &str,
    now: OffsetDateTime,
) -> Result<Option<UsedFactor>, AuthError> {
    let row: Option<TotpRow> = sqlx::query_as(TOTP_SQL)
        .bind(user_id)
        .fetch_optional(pool)
        .await?;
    let Some((ciphertext, nonce, key_id, last_used_step)) = row else {
        return Ok(None);
    };
    let nonce =
        <[u8; seal::NONCE_BYTES]>::try_from(nonce.as_slice()).map_err(|_| SealError::Corrupt)?;
    let seed = seal::open(
        key,
        user_id,
        &SealedSeed {
            ciphertext,
            nonce,
            key_id,
        },
    )?;
    let last_used_step = last_used_step.and_then(|step| u64::try_from(step).ok());
    let step = totp::verify(&seed, code, now.unix_timestamp(), last_used_step)?;
    Ok(step.map(|step| UsedFactor::Totp { step }))
}

async fn verify_recovery_code(
    pool: &PgPool,
    user_id: Uuid,
    code: &RecoveryCode,
) -> Result<Option<UsedFactor>, AuthError> {
    let stored: Option<String> = sqlx::query_scalar(RECOVERY_SQL)
        .bind(user_id)
        .bind(i16::from(code.slot()))
        .fetch_optional(pool)
        .await?;
    let verification = hashing::verify(code.digits(), stored.as_deref()).await?;
    Ok(matches!(verification, Verification::Verified { .. })
        .then_some(UsedFactor::Recovery { slot: code.slot() }))
}

async fn check_password(
    pool: &PgPool,
    key: &LoginEmailKey,
    email: &str,
    password: &Password,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<Checked, AuthError> {
    let password = password.expose();
    let email = normalize_email(email);
    let email_hash = key.email_hash(&email);
    let network = ip.map(throttle::network);

    let attempt_id = match start_attempt(
        pool,
        &email_hash,
        network.as_deref(),
        ip,
        None,
        Factor::Password,
        now,
    )
    .await?
    {
        Started::Throttled(retry_after) => return Ok(Checked::Throttled(retry_after)),
        Started::Pending(attempt_id) => attempt_id,
    };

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

async fn start_attempt(
    pool: &PgPool,
    email_hash: &[u8; 32],
    network: Option<&str>,
    ip: Option<IpAddr>,
    user_id: Option<Uuid>,
    factor: Factor,
    now: OffsetDateTime,
) -> Result<Started, AuthError> {
    let mut tx = pool.begin().await?;
    lock(&mut tx, email_hash).await?;
    let counts = throttle::counts(&mut tx, email_hash, network, now).await?;
    if let Some(wait) = counts.wait(now) {
        if !throttle::rejection_recorded(&mut tx, email_hash, network, &wait).await? {
            insert_attempt(
                &mut *tx,
                email_hash,
                user_id,
                ip,
                factor,
                Some("throttled"),
                now,
            )
            .await?;
        }
        tx.commit().await?;
        return Ok(Started::Throttled(wait.retry_after(now)));
    }
    let attempt_id = insert_attempt(
        &mut *tx,
        email_hash,
        user_id,
        ip,
        factor,
        Some("pending"),
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(Started::Pending(attempt_id))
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
    lock(&mut tx, email_hash).await?;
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
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    session_id: Uuid,
    rehashed: bool,
    reauth: bool,
    factor: Factor,
    ip: Option<IpAddr>,
) -> sqlx::Result<i64> {
    let user = user_id.to_string();
    audit::record(
        &mut **tx,
        &Entry::new(Actor::User(user_id), audit::LOGIN_SUCCESS)
            .target("user", &user)
            .details(json!({
                "factor": factor.as_str(),
                "session_id": session_id.to_string(),
                "rehashed": rehashed,
                "reauth": reauth,
            }))
            .ip(ip),
    )
    .await
}

async fn record_recovery_code_used(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    slot: u8,
    ip: Option<IpAddr>,
) -> sqlx::Result<i64> {
    let remaining: i64 = sqlx::query_scalar(REMAINING_SQL)
        .bind(user_id)
        .fetch_one(&mut **tx)
        .await?;
    let user = user_id.to_string();
    audit::record(
        &mut **tx,
        &Entry::new(Actor::User(user_id), audit::RECOVERY_CODE_USED)
            .target("user", &user)
            .details(json!({
                "slot": recovery::slot_letter(slot).to_string(),
                "remaining": remaining,
            }))
            .ip(ip),
    )
    .await
}

async fn lock(conn: &mut PgConnection, email_hash: &[u8; 32]) -> sqlx::Result<()> {
    sqlx::query(LOCK_SQL)
        .bind(LOGIN_LOCK_NAMESPACE)
        .bind(lock_key(email_hash))
        .execute(conn)
        .await?;
    Ok(())
}

async fn insert_attempt<'e>(
    executor: impl PgExecutor<'e>,
    email_hash: &[u8; 32],
    user_id: Option<Uuid>,
    ip: Option<IpAddr>,
    factor: Factor,
    reason: Option<&str>,
    now: OffsetDateTime,
) -> sqlx::Result<i64> {
    sqlx::query_scalar(INSERT_ATTEMPT_SQL)
        .bind(now)
        .bind(&email_hash[..])
        .bind(user_id)
        .bind(ip.map(|ip| ip.to_string()))
        .bind(false)
        .bind(factor.as_str())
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

fn lock_key(email_hash: &[u8; 32]) -> i32 {
    email_hash
        .first_chunk::<4>()
        .map_or(0, |bytes| i32::from_be_bytes(*bytes))
}
