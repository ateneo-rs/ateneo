// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::IpAddr;
use std::time::Duration;

use serde_json::json;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgPool, Postgres, Transaction};

use super::recovery::RecoveryCode;
use super::seal::{self, SealError, SealedSeed};
use super::totp::{self, TotpSeed};
use crate::audit::{self, Actor, Entry};
use crate::auth::AuthError;
use crate::auth::challenge;
use crate::auth::hashing;
use crate::auth::keys::EncryptionKey;
use crate::auth::login::{self, CodeCheck};
use crate::auth::session::{self, Session};

const STATE_SQL: &str = "SELECT confirmed_at IS NOT NULL FROM user_totp WHERE user_id = $1";

const UPSERT_PENDING_SQL: &str = "INSERT INTO user_totp \
     (user_id, secret_ciphertext, nonce, key_id, created_at) \
     VALUES ($1, $2, $3, $4, $5) \
     ON CONFLICT (user_id) DO UPDATE SET \
         secret_ciphertext = EXCLUDED.secret_ciphertext, \
         nonce = EXCLUDED.nonce, \
         key_id = EXCLUDED.key_id, \
         created_at = EXCLUDED.created_at, \
         last_used_step = NULL \
     WHERE user_totp.confirmed_at IS NULL";

const PENDING_SQL: &str = "SELECT secret_ciphertext, nonce, key_id \
     FROM user_totp WHERE user_id = $1 AND confirmed_at IS NULL";

const CONFIRM_SQL: &str = "UPDATE user_totp SET confirmed_at = $2, last_used_step = $3 \
     WHERE user_id = $1 AND confirmed_at IS NULL";

const DELETE_CODES_SQL: &str = "DELETE FROM user_recovery_codes WHERE user_id = $1";

const INSERT_CODE_SQL: &str = "INSERT INTO user_recovery_codes \
     (user_id, slot, code_hash, created_at) VALUES ($1, $2, $3, $4)";

const DELETE_TOTP_SQL: &str = "DELETE FROM user_totp WHERE user_id = $1";

const UNREADABLE_SQL: &str = "SELECT count(*) FROM user_totp \
     WHERE confirmed_at IS NOT NULL AND ($1::integer IS NULL OR key_id <> $1::integer)";

#[derive(Debug)]
pub enum TwoFactorOutcome<T> {
    Done(T),
    InvalidSession,
    ReauthRequired,
    AlreadyEnabled,
    NotStarted,
    NotEnabled,
    WrongCode,
    Throttled { retry_after: Duration },
}

enum Access {
    Granted(Session),
    InvalidSession,
    ReauthRequired,
}

pub async fn begin(
    pool: &PgPool,
    key: &EncryptionKey,
    token_text: &str,
    now: OffsetDateTime,
) -> Result<TwoFactorOutcome<TotpSeed>, AuthError> {
    let session = match access(pool, token_text, now).await? {
        Access::Granted(session) => session,
        Access::InvalidSession => return Ok(TwoFactorOutcome::InvalidSession),
        Access::ReauthRequired => return Ok(TwoFactorOutcome::ReauthRequired),
    };
    if confirmed(pool, session.user_id).await? == Some(true) {
        return Ok(TwoFactorOutcome::AlreadyEnabled);
    }
    let seed = TotpSeed::generate()?;
    let sealed = seal::seal(key, session.user_id, &seed)?;
    let stored = sqlx::query(UPSERT_PENDING_SQL)
        .bind(session.user_id)
        .bind(&sealed.ciphertext)
        .bind(&sealed.nonce[..])
        .bind(sealed.key_id)
        .bind(now)
        .execute(pool)
        .await?;
    if stored.rows_affected() == 0 {
        return Ok(TwoFactorOutcome::AlreadyEnabled);
    }
    Ok(TwoFactorOutcome::Done(seed))
}

pub async fn confirm(
    pool: &PgPool,
    key: &EncryptionKey,
    token_text: &str,
    code: &str,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<TwoFactorOutcome<Vec<RecoveryCode>>, AuthError> {
    let session = match access(pool, token_text, now).await? {
        Access::Granted(session) => session,
        Access::InvalidSession => return Ok(TwoFactorOutcome::InvalidSession),
        Access::ReauthRequired => return Ok(TwoFactorOutcome::ReauthRequired),
    };
    let user_id = session.user_id;
    let pending: Option<(Vec<u8>, Vec<u8>, i32)> = sqlx::query_as(PENDING_SQL)
        .bind(user_id)
        .fetch_optional(pool)
        .await?;
    let Some((ciphertext, nonce, key_id)) = pending else {
        return Ok(match confirmed(pool, user_id).await? {
            Some(true) => TwoFactorOutcome::AlreadyEnabled,
            _ => TwoFactorOutcome::NotStarted,
        });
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
    let Some(step) = totp::verify(&seed, code, now.unix_timestamp(), None)? else {
        return Ok(TwoFactorOutcome::WrongCode);
    };
    let step = i64::try_from(step).map_err(|_| AuthError::Clock)?;

    let codes = RecoveryCode::generate_set()?;
    let hashed = hash_codes(&codes).await?;
    let mut tx = pool.begin().await?;
    let done = sqlx::query(CONFIRM_SQL)
        .bind(user_id)
        .bind(now)
        .bind(step)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() != 1 {
        tx.rollback().await?;
        return Ok(TwoFactorOutcome::AlreadyEnabled);
    }
    store_codes(&mut tx, user_id, &hashed, now).await?;
    record(&mut tx, user_id, audit::TWO_FACTOR_ENABLE, json!({}), ip).await?;
    tx.commit().await?;
    Ok(TwoFactorOutcome::Done(codes))
}

pub async fn disable(
    pool: &PgPool,
    key: &EncryptionKey,
    token_text: &str,
    code: &str,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<TwoFactorOutcome<()>, AuthError> {
    let session = match access(pool, token_text, now).await? {
        Access::Granted(session) => session,
        Access::InvalidSession => return Ok(TwoFactorOutcome::InvalidSession),
        Access::ReauthRequired => return Ok(TwoFactorOutcome::ReauthRequired),
    };
    let user_id = session.user_id;
    if confirmed(pool, user_id).await? != Some(true) {
        return Ok(TwoFactorOutcome::NotEnabled);
    }
    let Some(email_hash) = login::primary_email_hash(pool, key, user_id).await? else {
        return Ok(TwoFactorOutcome::InvalidSession);
    };
    let (attempt_id, used) =
        match login::check_code(pool, key, user_id, &email_hash, code, ip, now).await? {
            CodeCheck::Throttled(retry_after) => {
                return Ok(TwoFactorOutcome::Throttled { retry_after });
            }
            CodeCheck::Rejected => return Ok(TwoFactorOutcome::WrongCode),
            CodeCheck::Accepted { attempt_id, used } => (attempt_id, used),
        };

    let mut tx = pool.begin().await?;
    if !login::consume(&mut tx, user_id, used, now).await? {
        tx.rollback().await?;
        login::reject_code(pool, attempt_id, user_id, &email_hash, ip, now).await?;
        return Ok(TwoFactorOutcome::WrongCode);
    }
    login::finish_code(&mut *tx, attempt_id, user_id).await?;
    sqlx::query(DELETE_TOTP_SQL)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(DELETE_CODES_SQL)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    challenge::delete_for_user(&mut *tx, user_id).await?;
    record(
        &mut tx,
        user_id,
        audit::TWO_FACTOR_DISABLE,
        json!({ "factor": used.factor().as_str() }),
        ip,
    )
    .await?;
    tx.commit().await?;
    Ok(TwoFactorOutcome::Done(()))
}

pub async fn regenerate_codes(
    pool: &PgPool,
    token_text: &str,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<TwoFactorOutcome<Vec<RecoveryCode>>, AuthError> {
    let session = match access(pool, token_text, now).await? {
        Access::Granted(session) => session,
        Access::InvalidSession => return Ok(TwoFactorOutcome::InvalidSession),
        Access::ReauthRequired => return Ok(TwoFactorOutcome::ReauthRequired),
    };
    let user_id = session.user_id;
    if confirmed(pool, user_id).await? != Some(true) {
        return Ok(TwoFactorOutcome::NotEnabled);
    }
    let codes = RecoveryCode::generate_set()?;
    let hashed = hash_codes(&codes).await?;
    let mut tx = pool.begin().await?;
    store_codes(&mut tx, user_id, &hashed, now).await?;
    record(
        &mut tx,
        user_id,
        audit::RECOVERY_CODES_REGENERATE,
        json!({}),
        ip,
    )
    .await?;
    tx.commit().await?;
    Ok(TwoFactorOutcome::Done(codes))
}

pub async fn unreadable_seeds(pool: &PgPool, key: Option<&EncryptionKey>) -> sqlx::Result<i64> {
    let key_id = key.and_then(|key| i32::try_from(key.id()).ok());
    sqlx::query_scalar(UNREADABLE_SQL)
        .bind(key_id)
        .fetch_one(pool)
        .await
}

async fn access(pool: &PgPool, token_text: &str, now: OffsetDateTime) -> Result<Access, AuthError> {
    let Some(session) = session::check(pool, token_text, now).await? else {
        return Ok(Access::InvalidSession);
    };
    if !session.recently_authenticated(now) {
        return Ok(Access::ReauthRequired);
    }
    Ok(Access::Granted(session))
}

async fn confirmed(pool: &PgPool, user_id: Uuid) -> sqlx::Result<Option<bool>> {
    sqlx::query_scalar(STATE_SQL)
        .bind(user_id)
        .fetch_optional(pool)
        .await
}

async fn hash_codes(codes: &[RecoveryCode]) -> Result<Vec<(i16, String)>, AuthError> {
    let mut hashed = Vec::with_capacity(codes.len());
    for code in codes {
        hashed.push((i16::from(code.slot()), hashing::hash(code.digits()).await?));
    }
    Ok(hashed)
}

async fn store_codes(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    hashed: &[(i16, String)],
    now: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query(DELETE_CODES_SQL)
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    for (slot, hash) in hashed {
        sqlx::query(INSERT_CODE_SQL)
            .bind(user_id)
            .bind(slot)
            .bind(hash)
            .bind(now)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

async fn record(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    action: &str,
    details: serde_json::Value,
    ip: Option<IpAddr>,
) -> sqlx::Result<i64> {
    let user = user_id.to_string();
    audit::record(
        &mut **tx,
        &Entry::new(Actor::User(user_id), action)
            .target("user", &user)
            .details(details)
            .ip(ip),
    )
    .await
}
