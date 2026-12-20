// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde_json::json;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgConnection, PgExecutor, PgPool};

use super::authz::SUPER_ADMIN_ROLE;
use super::context::Context;
use super::hashing::{self, HashError};
use super::mfa;
use super::policy::{self, Problem};
use super::roles::ROLES_LOCK_NAMESPACE;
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

pub struct NewAdmin<'a> {
    pub display_name: &'a str,
    pub email: &'a str,
    pub password: &'a str,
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
    if let Err(problem) = policy::check(new.password, &context(domain, &display_name, &email)) {
        return Ok(Err(Invalid::Password(problem)));
    }
    let password_hash = hashing::hash(new.password).await?;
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
