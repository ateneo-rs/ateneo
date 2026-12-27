// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde_json::json;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgConnection, PgExecutor, PgPool};

use super::authz::SUPER_ADMIN_ROLE;
use super::challenge;
use super::context::Context;
use super::hashing::{self, HashError};
use super::keys::LoginEmailKey;
use super::mfa;
use super::password::Password;
use super::policy::{self, Problem};
use super::roles::ROLES_LOCK_NAMESPACE;
use super::session::{self, RevokeReason, SENSITIVE_IDLE_TIMEOUT};
use crate::audit::{self, Entry};
use crate::settings::{self, SiteState};

pub const NAME_MAX_CHARS: usize = 200;
pub const EMAIL_MAX_CHARS: usize = 254;

const LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1, 0)";

const COUNT_SQL: &str = "SELECT count(*) FROM role_assignments ra \
     JOIN roles r ON r.id = ra.role_id \
     JOIN users u ON u.id = ra.user_id \
     WHERE r.key = $1 AND u.status = 'active'";

const INSERT_USER_SQL: &str = "INSERT INTO users \
     (kind, display_name, password_hash, password_changed_at, created_at, updated_at) \
     VALUES ('staff', $1, $2, $3, $3, $3) RETURNING id";

const INSERT_EMAIL_SQL: &str = "INSERT INTO user_emails (user_id, email, is_primary, created_at) \
     VALUES ($1, $2, true, $3) ON CONFLICT DO NOTHING RETURNING id";

const ASSIGN_SQL: &str = "INSERT INTO role_assignments (user_id, role_id, assigned_at) \
     SELECT $1, id, $3 FROM roles WHERE key = $2";

const LIST_SQL: &str = "SELECT u.id, u.display_name, e.email, \
            EXISTS (SELECT 1 FROM user_totp t \
                    WHERE t.user_id = u.id AND t.confirmed_at IS NOT NULL), \
            (SELECT count(*) FROM sessions s \
             WHERE s.user_id = u.id AND s.revoked_at IS NULL \
               AND s.expires_at > $2 AND s.last_seen_at > $3) \
     FROM users u \
     JOIN user_emails e ON e.user_id = u.id AND e.is_primary \
     JOIN role_assignments ra ON ra.user_id = u.id \
     JOIN roles r ON r.id = ra.role_id \
     WHERE r.key = $1 AND u.status = 'active' AND ($4::uuid IS NULL OR u.id = $4) \
     ORDER BY lower(e.email)";

const LOOKUP_SQL: &str = "SELECT u.id, u.status, EXISTS ( \
         SELECT 1 FROM role_assignments ra JOIN roles r ON r.id = ra.role_id \
         WHERE ra.user_id = u.id AND r.key = $2) \
     FROM user_emails e JOIN users u ON u.id = e.user_id \
     WHERE lower(e.email) = lower($1)";

const LOCK_ACCOUNT_SQL: &str = "SELECT u.status, EXISTS ( \
         SELECT 1 FROM role_assignments ra JOIN roles r ON r.id = ra.role_id \
         WHERE ra.user_id = u.id AND r.key = $2) \
     FROM users u WHERE u.id = $1 FOR UPDATE";

const SET_PASSWORD_SQL: &str = "UPDATE users \
     SET password_hash = $2, password_changed_at = $3, updated_at = $3 WHERE id = $1";

const DELETE_TOTP_SQL: &str =
    "DELETE FROM user_totp WHERE user_id = $1 RETURNING confirmed_at IS NOT NULL";

const DELETE_CODES_SQL: &str = "DELETE FROM user_recovery_codes WHERE user_id = $1";

const EMAILS_SQL: &str = "SELECT email FROM user_emails WHERE user_id = $1";

const CLEAR_ATTEMPTS_SQL: &str =
    "DELETE FROM login_attempts WHERE email_hash = ANY($1) AND NOT success";

pub struct NewAdmin<'a> {
    pub display_name: &'a str,
    pub email: &'a str,
    pub password: &'a Password,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    Name,
    Email,
    Password(Problem),
}

pub struct Account {
    display_name: String,
    email: String,
    password_hash: String,
}

impl Account {
    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    pub fn email(&self) -> &str {
        &self.email
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Created {
        user_id: Uuid,
        other_super_admins: i64,
    },
    EmailTaken,
    NotInstalled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuperAdmin {
    pub user_id: Uuid,
    pub display_name: String,
    pub email: String,
    pub two_factor: bool,
    pub open_sessions: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    SuperAdmin(SuperAdmin),
    NotSuperAdmin,
    Disabled,
    Missing,
}

pub struct NewPassword {
    hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub closed_sessions: u64,
    pub two_factor_removed: bool,
    pub cleared_attempts: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetOutcome {
    Done(Report),
    NotSuperAdmin,
    Disabled,
    Missing,
}

pub fn clean_name(text: &str) -> Option<String> {
    let name = text.trim();
    let valid =
        (1..=NAME_MAX_CHARS).contains(&name.chars().count()) && !name.chars().any(char::is_control);
    valid.then(|| name.to_string())
}

pub fn clean_email(text: &str) -> Option<String> {
    let email = text.trim();
    let (local, host) = email.split_once('@')?;
    let valid = email.chars().count() <= EMAIL_MAX_CHARS
        && !local.is_empty()
        && !host.is_empty()
        && !host.contains('@')
        && !email.chars().any(|c| c.is_whitespace() || c.is_control());
    valid.then(|| email.to_string())
}

pub fn context<'a>(domain: &'a str, display_name: &'a str, email: &'a str) -> Context<'a> {
    Context {
        domain,
        institution_name: None,
        institution_acronym: None,
        person_name: display_name,
        email,
    }
}

pub async fn prepare(
    new: &NewAdmin<'_>,
    domain: &str,
) -> Result<Result<Account, Invalid>, HashError> {
    let Some(display_name) = clean_name(new.display_name) else {
        return Ok(Err(Invalid::Name));
    };
    let Some(email) = clean_email(new.email) else {
        return Ok(Err(Invalid::Email));
    };
    let password = new.password.expose();
    if let Err(problem) = policy::check(password, &context(domain, &display_name, &email)) {
        return Ok(Err(Invalid::Password(problem)));
    }
    let password_hash = hashing::hash(password).await?;
    Ok(Ok(Account {
        display_name,
        email,
        password_hash,
    }))
}

pub async fn active_super_admins<'e>(executor: impl PgExecutor<'e>) -> sqlx::Result<i64> {
    sqlx::query_scalar(COUNT_SQL)
        .bind(SUPER_ADMIN_ROLE)
        .fetch_one(executor)
        .await
}

pub async fn super_admins<'e>(
    executor: impl PgExecutor<'e>,
    now: OffsetDateTime,
) -> sqlx::Result<Vec<SuperAdmin>> {
    listed(executor, None, now).await
}

async fn listed<'e>(
    executor: impl PgExecutor<'e>,
    user_id: Option<Uuid>,
    now: OffsetDateTime,
) -> sqlx::Result<Vec<SuperAdmin>> {
    let rows: Vec<(Uuid, String, String, bool, i64)> = sqlx::query_as(LIST_SQL)
        .bind(SUPER_ADMIN_ROLE)
        .bind(now)
        .bind(now - SENSITIVE_IDLE_TIMEOUT)
        .bind(user_id)
        .fetch_all(executor)
        .await?;
    Ok(rows
        .into_iter()
        .map(
            |(user_id, display_name, email, two_factor, open_sessions)| SuperAdmin {
                user_id,
                display_name,
                email,
                two_factor,
                open_sessions,
            },
        )
        .collect())
}

pub async fn find(pool: &PgPool, email: &str, now: OffsetDateTime) -> sqlx::Result<Found> {
    let row: Option<(Uuid, String, bool)> = sqlx::query_as(LOOKUP_SQL)
        .bind(email.trim())
        .bind(SUPER_ADMIN_ROLE)
        .fetch_optional(pool)
        .await?;
    Ok(match row {
        None => Found::Missing,
        Some((_, _, false)) => Found::NotSuperAdmin,
        Some((_, status, true)) if status != "active" => Found::Disabled,
        Some((user_id, _, true)) => match listed(pool, Some(user_id), now).await?.pop() {
            Some(account) => Found::SuperAdmin(account),
            None => Found::Missing,
        },
    })
}

pub async fn prepare_password(
    password: &Password,
    domain: &str,
    account: &SuperAdmin,
) -> Result<Result<NewPassword, Problem>, HashError> {
    let password = password.expose();
    let context = context(domain, &account.display_name, &account.email);
    if let Err(problem) = policy::check(password, &context) {
        return Ok(Err(problem));
    }
    let hash = hashing::hash(password).await?;
    Ok(Ok(NewPassword { hash }))
}

pub async fn reset_super_admin(
    pool: &PgPool,
    login_key: Option<&LoginEmailKey>,
    user_id: Uuid,
    password: &NewPassword,
    now: OffsetDateTime,
) -> sqlx::Result<ResetOutcome> {
    let mut tx = pool.begin().await?;
    sqlx::query(LOCK_SQL)
        .bind(ROLES_LOCK_NAMESPACE)
        .execute(&mut *tx)
        .await?;
    let account: Option<(String, bool)> = sqlx::query_as(LOCK_ACCOUNT_SQL)
        .bind(user_id)
        .bind(SUPER_ADMIN_ROLE)
        .fetch_optional(&mut *tx)
        .await?;
    match account {
        None => return Ok(ResetOutcome::Missing),
        Some((_, false)) => return Ok(ResetOutcome::NotSuperAdmin),
        Some((status, true)) if status != "active" => return Ok(ResetOutcome::Disabled),
        Some(_) => {}
    }

    sqlx::query(SET_PASSWORD_SQL)
        .bind(user_id)
        .bind(&password.hash)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    let removed: Option<bool> = sqlx::query_scalar(DELETE_TOTP_SQL)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
    sqlx::query(DELETE_CODES_SQL)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    challenge::delete_for_user(&mut *tx, user_id).await?;
    let idle = session::idle_timeout(&mut *tx, user_id).await?;
    session::expire_idle(&mut *tx, user_id, idle, now).await?;
    let closed_sessions = session::revoke_all(&mut tx, user_id, RevokeReason::Reset, now).await?;
    let cleared_attempts = match login_key {
        Some(key) => {
            let emails: Vec<String> = sqlx::query_scalar(EMAILS_SQL)
                .bind(user_id)
                .fetch_all(&mut *tx)
                .await?;
            let hashes: Vec<Vec<u8>> = emails
                .iter()
                .map(|email| key.email_hash(email).to_vec())
                .collect();
            let done = sqlx::query(CLEAR_ATTEMPTS_SQL)
                .bind(hashes)
                .execute(&mut *tx)
                .await?;
            Some(done.rows_affected())
        }
        None => None,
    };
    mfa::restart_grace(&mut *tx, user_id, now).await?;

    let report = Report {
        closed_sessions,
        two_factor_removed: removed.unwrap_or(false),
        cleared_attempts,
    };
    let target = user_id.to_string();
    audit::record(
        &mut *tx,
        &Entry::console(audit::ADMIN_RESET)
            .target("user", &target)
            .details(json!({
                "closed_sessions": report.closed_sessions,
                "two_factor_removed": report.two_factor_removed,
                "cleared_attempts": report.cleared_attempts,
            })),
    )
    .await?;
    tx.commit().await?;
    Ok(ResetOutcome::Done(report))
}

pub async fn create_super_admin(
    pool: &PgPool,
    account: &Account,
    now: OffsetDateTime,
) -> sqlx::Result<Outcome> {
    let mut tx = pool.begin().await?;
    let outcome = insert(&mut tx, account, now).await?;
    if matches!(outcome, Outcome::Created { .. }) {
        tx.commit().await?;
    }
    Ok(outcome)
}

pub(crate) async fn insert(
    conn: &mut PgConnection,
    account: &Account,
    now: OffsetDateTime,
) -> sqlx::Result<Outcome> {
    sqlx::query(LOCK_SQL)
        .bind(ROLES_LOCK_NAMESPACE)
        .execute(&mut *conn)
        .await?;
    let Some(state) = settings::get_text(&mut *conn, settings::SITE_STATE).await? else {
        return Ok(Outcome::NotInstalled);
    };
    let other_super_admins = active_super_admins(&mut *conn).await?;
    let user_id: Uuid = sqlx::query_scalar(INSERT_USER_SQL)
        .bind(&account.display_name)
        .bind(&account.password_hash)
        .bind(now)
        .fetch_one(&mut *conn)
        .await?;
    let email: Option<Uuid> = sqlx::query_scalar(INSERT_EMAIL_SQL)
        .bind(user_id)
        .bind(&account.email)
        .bind(now)
        .fetch_optional(&mut *conn)
        .await?;
    if email.is_none() {
        return Ok(Outcome::EmailTaken);
    }
    let assigned = sqlx::query(ASSIGN_SQL)
        .bind(user_id)
        .bind(SUPER_ADMIN_ROLE)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    if assigned.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound);
    }
    mfa::recompute(&mut *conn, user_id, now).await?;
    if state == SiteState::InstallIncomplete.as_str() {
        settings::set(
            &mut *conn,
            settings::SITE_STATE,
            &json!(SiteState::Fresh.as_str()),
        )
        .await?;
    }
    let target = user_id.to_string();
    audit::record(
        &mut *conn,
        &Entry::console(audit::ADMIN_CREATE)
            .target("user", &target)
            .details(json!({ "other_super_admins": other_super_admins })),
    )
    .await?;
    Ok(Outcome::Created {
        user_id,
        other_super_admins,
    })
}
