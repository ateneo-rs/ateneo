// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::BTreeSet;
use std::net::IpAddr;

use serde_json::{Value, json};
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};

use super::authz::{self, DenyReason, Principal, SUPER_ADMIN_ROLE};
use super::mfa;
use super::permission::Permission;
use crate::audit::{self, Actor, Entry};
use crate::auth::AuthError;
use crate::auth::challenge;
use crate::auth::session::{self, RevokeReason};

pub const ROLES_LOCK_NAMESPACE: i32 = 0x4154_524c;
pub const NAME_MAX_CHARS: usize = 100;

const LOCK_SQL: &str = "SELECT pg_advisory_xact_lock($1, 0)";

const ROLE_SQL: &str = "SELECT key, name, is_builtin FROM roles WHERE id = $1";

const ROLE_PERMISSIONS_SQL: &str = "SELECT permission FROM role_permissions WHERE role_id = $1";

const INSERT_ROLE_SQL: &str = "INSERT INTO roles (name, created_at) VALUES ($1, $2) \
     ON CONFLICT DO NOTHING RETURNING id";

const INSERT_PERMISSIONS_SQL: &str =
    "INSERT INTO role_permissions (role_id, permission) SELECT $1, unnest($2::text[])";

const DELETE_PERMISSIONS_SQL: &str = "DELETE FROM role_permissions WHERE role_id = $1";

const IN_USE_SQL: &str = "SELECT EXISTS (SELECT 1 FROM role_assignments WHERE role_id = $1)";

const DELETE_ROLE_SQL: &str = "DELETE FROM roles WHERE id = $1";

const USER_SQL: &str = "SELECT kind, status FROM users WHERE id = $1";

const ASSIGN_SQL: &str = "INSERT INTO role_assignments (user_id, role_id, assigned_by, assigned_at) \
     VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING";

const UNASSIGN_SQL: &str = "DELETE FROM role_assignments WHERE user_id = $1 AND role_id = $2";

const OTHER_SUPER_ADMINS_SQL: &str = "SELECT count(*) FROM role_assignments ra \
     JOIN roles r ON r.id = ra.role_id \
     JOIN users u ON u.id = ra.user_id \
     WHERE r.key = $1 AND u.status = 'active' AND u.id <> $2";

const SET_STATUS_SQL: &str = "UPDATE users SET status = $2, disabled_at = $3, updated_at = $4 \
     WHERE id = $1 AND status <> $2";

type Operation = (&'static str, Permission);

const CREATE: Operation = (audit::ROLE_CREATE, Permission::RolesManage);
const UPDATE: Operation = (audit::ROLE_UPDATE, Permission::RolesManage);
const DELETE: Operation = (audit::ROLE_DELETE, Permission::RolesManage);
const ASSIGN: Operation = (audit::ROLE_ASSIGN, Permission::UsersManage);
const UNASSIGN: Operation = (audit::ROLE_UNASSIGN, Permission::UsersManage);
const DISABLE: Operation = (audit::USER_DISABLE, Permission::UsersManage);
const ENABLE: Operation = (audit::USER_ENABLE, Permission::UsersManage);

#[derive(Debug, PartialEq, Eq)]
pub enum RoleOutcome<T> {
    Done(T),
    Unchanged,
    InvalidSession,
    Denied,
    NotFound,
    NotStaff,
    Builtin,
    InUse,
    InvalidName,
    NameTaken,
    LastSuperAdmin,
    TwoFactorRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountStatus {
    Active,
    Disabled,
}

impl AccountStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Disabled => "disabled",
        }
    }
}

struct Role {
    key: Option<String>,
    name: String,
    builtin: bool,
}

impl Role {
    fn is_super_admin(&self) -> bool {
        self.key.as_deref() == Some(SUPER_ADMIN_ROLE)
    }
}

struct Account {
    staff: bool,
    active: bool,
}

type Acting = (Transaction<'static, Postgres>, Principal);

pub async fn create_role(
    pool: &PgPool,
    token_text: &str,
    name: &str,
    permissions: &[Permission],
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<RoleOutcome<Uuid>, AuthError> {
    let (mut tx, actor) = match start(pool, token_text, CREATE, ip, now).await? {
        Ok(acting) => acting,
        Err(outcome) => return Ok(outcome),
    };
    if !actor.has(Permission::RolesManage) {
        return deny(tx, &actor, CREATE, DenyReason::MissingPermission, ip).await;
    }
    let wanted: BTreeSet<Permission> = permissions.iter().copied().collect();
    if !actor.has_all(&wanted) {
        return deny(tx, &actor, CREATE, DenyReason::GrantsMore, ip).await;
    }
    let Some(name) = valid_name(name) else {
        return Ok(RoleOutcome::InvalidName);
    };
    let id: Option<Uuid> = sqlx::query_scalar(INSERT_ROLE_SQL)
        .bind(name)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
    let Some(id) = id else {
        return Ok(RoleOutcome::NameTaken);
    };
    store_permissions(&mut tx, id, &wanted).await?;
    let details = json!({ "name": name, "permissions": names(&wanted) });
    record(&mut tx, &actor, CREATE, ("role", id), details, ip).await?;
    tx.commit().await?;
    Ok(RoleOutcome::Done(id))
}

pub async fn update_role(
    pool: &PgPool,
    token_text: &str,
    role_id: Uuid,
    permissions: &[Permission],
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<RoleOutcome<()>, AuthError> {
    let (mut tx, actor) = match start(pool, token_text, UPDATE, ip, now).await? {
        Ok(acting) => acting,
        Err(outcome) => return Ok(outcome),
    };
    if !actor.has(Permission::RolesManage) {
        return deny(tx, &actor, UPDATE, DenyReason::MissingPermission, ip).await;
    }
    let Some(role) = find_role(&mut tx, role_id).await? else {
        return Ok(RoleOutcome::NotFound);
    };
    if role.builtin {
        return Ok(RoleOutcome::Builtin);
    }
    let current = role_permissions(&mut tx, role_id).await?;
    let wanted: BTreeSet<Permission> = permissions.iter().copied().collect();
    let touched: BTreeSet<Permission> = current.union(&wanted).copied().collect();
    if !actor.has_all(&touched) {
        return deny(tx, &actor, UPDATE, DenyReason::GrantsMore, ip).await;
    }
    if current == wanted {
        return Ok(RoleOutcome::Unchanged);
    }
    sqlx::query(DELETE_PERMISSIONS_SQL)
        .bind(role_id)
        .execute(&mut *tx)
        .await?;
    store_permissions(&mut tx, role_id, &wanted).await?;
    mfa::recompute_role(&mut tx, role_id, now).await?;
    let added: BTreeSet<Permission> = wanted.difference(&current).copied().collect();
    let removed: BTreeSet<Permission> = current.difference(&wanted).copied().collect();
    let details = json!({
        "name": role.name,
        "added": names(&added),
        "removed": names(&removed),
    });
    record(&mut tx, &actor, UPDATE, ("role", role_id), details, ip).await?;
    tx.commit().await?;
    Ok(RoleOutcome::Done(()))
}

pub async fn delete_role(
    pool: &PgPool,
    token_text: &str,
    role_id: Uuid,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<RoleOutcome<()>, AuthError> {
    let (mut tx, actor) = match start(pool, token_text, DELETE, ip, now).await? {
        Ok(acting) => acting,
        Err(outcome) => return Ok(outcome),
    };
    if !actor.has(Permission::RolesManage) {
        return deny(tx, &actor, DELETE, DenyReason::MissingPermission, ip).await;
    }
    let Some(role) = find_role(&mut tx, role_id).await? else {
        return Ok(RoleOutcome::NotFound);
    };
    if role.builtin {
        return Ok(RoleOutcome::Builtin);
    }
    let current = role_permissions(&mut tx, role_id).await?;
    if !actor.has_all(&current) {
        return deny(tx, &actor, DELETE, DenyReason::GrantsMore, ip).await;
    }
    let in_use: bool = sqlx::query_scalar(IN_USE_SQL)
        .bind(role_id)
        .fetch_one(&mut *tx)
        .await?;
    if in_use {
        return Ok(RoleOutcome::InUse);
    }
    sqlx::query(DELETE_ROLE_SQL)
        .bind(role_id)
        .execute(&mut *tx)
        .await?;
    let details = json!({ "name": role.name, "permissions": names(&current) });
    record(&mut tx, &actor, DELETE, ("role", role_id), details, ip).await?;
    tx.commit().await?;
    Ok(RoleOutcome::Done(()))
}

pub async fn assign(
    pool: &PgPool,
    token_text: &str,
    user_id: Uuid,
    role_id: Uuid,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<RoleOutcome<()>, AuthError> {
    let (mut tx, actor) = match start(pool, token_text, ASSIGN, ip, now).await? {
        Ok(acting) => acting,
        Err(outcome) => return Ok(outcome),
    };
    if !actor.has(Permission::UsersManage) {
        return deny(tx, &actor, ASSIGN, DenyReason::MissingPermission, ip).await;
    }
    let Some(role) = find_role(&mut tx, role_id).await? else {
        return Ok(RoleOutcome::NotFound);
    };
    let Some(account) = find_account(&mut tx, user_id).await? else {
        return Ok(RoleOutcome::NotFound);
    };
    if !account.staff {
        return Ok(RoleOutcome::NotStaff);
    }
    if let Some(reason) = role_refusal(&mut tx, &actor, &role, role_id, user_id).await? {
        return deny(tx, &actor, ASSIGN, reason, ip).await;
    }
    let inserted = sqlx::query(ASSIGN_SQL)
        .bind(user_id)
        .bind(role_id)
        .bind(actor.user_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    if inserted.rows_affected() == 0 {
        return Ok(RoleOutcome::Unchanged);
    }
    mfa::recompute(&mut tx, user_id, now).await?;
    let details = json!({ "role_id": role_id.to_string(), "role": role.name });
    record(&mut tx, &actor, ASSIGN, ("user", user_id), details, ip).await?;
    tx.commit().await?;
    Ok(RoleOutcome::Done(()))
}

pub async fn unassign(
    pool: &PgPool,
    token_text: &str,
    user_id: Uuid,
    role_id: Uuid,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<RoleOutcome<()>, AuthError> {
    let (mut tx, actor) = match start(pool, token_text, UNASSIGN, ip, now).await? {
        Ok(acting) => acting,
        Err(outcome) => return Ok(outcome),
    };
    if !actor.has(Permission::UsersManage) {
        return deny(tx, &actor, UNASSIGN, DenyReason::MissingPermission, ip).await;
    }
    let Some(role) = find_role(&mut tx, role_id).await? else {
        return Ok(RoleOutcome::NotFound);
    };
    let Some(account) = find_account(&mut tx, user_id).await? else {
        return Ok(RoleOutcome::NotFound);
    };
    if let Some(reason) = role_refusal(&mut tx, &actor, &role, role_id, user_id).await? {
        return deny(tx, &actor, UNASSIGN, reason, ip).await;
    }
    if role.is_super_admin() && account.active && other_super_admins(&mut tx, user_id).await? == 0 {
        return Ok(RoleOutcome::LastSuperAdmin);
    }
    let removed = sqlx::query(UNASSIGN_SQL)
        .bind(user_id)
        .bind(role_id)
        .execute(&mut *tx)
        .await?;
    if removed.rows_affected() == 0 {
        return Ok(RoleOutcome::Unchanged);
    }
    mfa::recompute(&mut tx, user_id, now).await?;
    let details = json!({ "role_id": role_id.to_string(), "role": role.name });
    record(&mut tx, &actor, UNASSIGN, ("user", user_id), details, ip).await?;
    tx.commit().await?;
    Ok(RoleOutcome::Done(()))
}

pub async fn set_status(
    pool: &PgPool,
    token_text: &str,
    user_id: Uuid,
    status: AccountStatus,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<RoleOutcome<()>, AuthError> {
    let operation = match status {
        AccountStatus::Active => ENABLE,
        AccountStatus::Disabled => DISABLE,
    };
    let (mut tx, actor) = match start(pool, token_text, operation, ip, now).await? {
        Ok(acting) => acting,
        Err(outcome) => return Ok(outcome),
    };
    if !actor.has(Permission::UsersManage) {
        return deny(tx, &actor, operation, DenyReason::MissingPermission, ip).await;
    }
    let Some(account) = find_account(&mut tx, user_id).await? else {
        return Ok(RoleOutcome::NotFound);
    };
    if !account.staff {
        return Ok(RoleOutcome::NotStaff);
    }
    let target = authz::grants(&mut tx, user_id).await?;
    if target.super_admin && !actor.super_admin {
        return deny(tx, &actor, operation, DenyReason::SuperAdminOnly, ip).await;
    }
    if status == AccountStatus::Disabled
        && target.super_admin
        && account.active
        && other_super_admins(&mut tx, user_id).await? == 0
    {
        return Ok(RoleOutcome::LastSuperAdmin);
    }
    let disabled_at = (status == AccountStatus::Disabled).then_some(now);
    let changed = sqlx::query(SET_STATUS_SQL)
        .bind(user_id)
        .bind(status.as_str())
        .bind(disabled_at)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    if changed.rows_affected() == 0 {
        return Ok(RoleOutcome::Unchanged);
    }
    let details = if status == AccountStatus::Disabled {
        let closed = session::revoke_all(&mut tx, user_id, RevokeReason::Disabled, now).await?;
        challenge::delete_for_user(&mut *tx, user_id).await?;
        json!({ "sessions_closed": closed })
    } else {
        json!({})
    };
    record(&mut tx, &actor, operation, ("user", user_id), details, ip).await?;
    tx.commit().await?;
    Ok(RoleOutcome::Done(()))
}

async fn start<T>(
    pool: &PgPool,
    token_text: &str,
    operation: Operation,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<Result<Acting, RoleOutcome<T>>, AuthError> {
    let Some(session) = session::check(pool, token_text, now).await? else {
        return Ok(Err(RoleOutcome::InvalidSession));
    };
    mfa::start_grace(pool, session.user_id, now).await?;
    let mut tx = pool.begin().await?;
    sqlx::query(LOCK_SQL)
        .bind(ROLES_LOCK_NAMESPACE)
        .execute(&mut *tx)
        .await?;
    let Some(actor) = authz::load(&mut tx, session.user_id).await? else {
        return Ok(Err(RoleOutcome::InvalidSession));
    };
    if mfa::state(&mut tx, &actor, now).await? == mfa::State::Overdue {
        let reason = DenyReason::TwoFactorRequired;
        return deny(tx, &actor, operation, reason, ip).await.map(Err);
    }
    Ok(Ok((tx, actor)))
}

async fn deny<T>(
    mut tx: Transaction<'_, Postgres>,
    actor: &Principal,
    (action, permission): Operation,
    reason: DenyReason,
    ip: Option<IpAddr>,
) -> Result<RoleOutcome<T>, AuthError> {
    authz::record_denied(&mut *tx, actor.user_id, action, permission, reason, ip).await?;
    tx.commit().await?;
    Ok(match reason {
        DenyReason::TwoFactorRequired => RoleOutcome::TwoFactorRequired,
        _ => RoleOutcome::Denied,
    })
}

async fn role_refusal(
    conn: &mut PgConnection,
    actor: &Principal,
    role: &Role,
    role_id: Uuid,
    user_id: Uuid,
) -> sqlx::Result<Option<DenyReason>> {
    if role.is_super_admin() && !actor.super_admin {
        return Ok(Some(DenyReason::SuperAdminOnly));
    }
    let target = authz::grants(conn, user_id).await?;
    if target.super_admin && !actor.super_admin {
        return Ok(Some(DenyReason::SuperAdminOnly));
    }
    let permissions = role_permissions(conn, role_id).await?;
    if !actor.has_all(&permissions) {
        return Ok(Some(DenyReason::GrantsMore));
    }
    Ok(None)
}

async fn find_role(conn: &mut PgConnection, role_id: Uuid) -> sqlx::Result<Option<Role>> {
    let row: Option<(Option<String>, String, bool)> = sqlx::query_as(ROLE_SQL)
        .bind(role_id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row.map(|(key, name, builtin)| Role { key, name, builtin }))
}

async fn find_account(conn: &mut PgConnection, user_id: Uuid) -> sqlx::Result<Option<Account>> {
    let row: Option<(String, String)> = sqlx::query_as(USER_SQL)
        .bind(user_id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row.map(|(kind, status)| Account {
        staff: kind == "staff",
        active: status == AccountStatus::Active.as_str(),
    }))
}

async fn role_permissions(
    conn: &mut PgConnection,
    role_id: Uuid,
) -> sqlx::Result<BTreeSet<Permission>> {
    let rows: Vec<String> = sqlx::query_scalar(ROLE_PERMISSIONS_SQL)
        .bind(role_id)
        .fetch_all(&mut *conn)
        .await?;
    Ok(rows
        .iter()
        .filter_map(|text| Permission::parse(text))
        .collect())
}

async fn store_permissions(
    conn: &mut PgConnection,
    role_id: Uuid,
    permissions: &BTreeSet<Permission>,
) -> sqlx::Result<()> {
    sqlx::query(INSERT_PERMISSIONS_SQL)
        .bind(role_id)
        .bind(names(permissions))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn other_super_admins(conn: &mut PgConnection, user_id: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar(OTHER_SUPER_ADMINS_SQL)
        .bind(SUPER_ADMIN_ROLE)
        .bind(user_id)
        .fetch_one(&mut *conn)
        .await
}

async fn record(
    conn: &mut PgConnection,
    actor: &Principal,
    (action, _): Operation,
    (target_type, target): (&str, Uuid),
    details: Value,
    ip: Option<IpAddr>,
) -> sqlx::Result<i64> {
    let target = target.to_string();
    audit::record(
        &mut *conn,
        &Entry::new(Actor::User(actor.user_id), action)
            .target(target_type, &target)
            .details(details)
            .ip(ip),
    )
    .await
}

fn valid_name(name: &str) -> Option<&str> {
    let name = name.trim();
    let valid = !name.is_empty()
        && name.chars().count() <= NAME_MAX_CHARS
        && !name.chars().any(char::is_control);
    valid.then_some(name)
}

fn names(permissions: &BTreeSet<Permission>) -> Vec<&'static str> {
    permissions
        .iter()
        .copied()
        .map(Permission::as_str)
        .collect()
}
