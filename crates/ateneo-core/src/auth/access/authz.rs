// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::BTreeSet;
use std::net::IpAddr;

use serde_json::json;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgConnection, PgExecutor, PgPool};

use super::mfa;
use super::permission::Permission;
use crate::audit::{self, Actor, Entry};
use crate::auth::AuthError;
use crate::auth::session;

pub const SUPER_ADMIN_ROLE: &str = "super_admin";

const ACTIVE_SQL: &str =
    "SELECT id FROM users WHERE id = $1 AND kind = 'staff' AND status = 'active'";

const GRANTS_SQL: &str = "SELECT r.key IS NOT DISTINCT FROM $2, rp.permission \
     FROM role_assignments ra \
     JOIN roles r ON r.id = ra.role_id \
     LEFT JOIN role_permissions rp ON rp.role_id = r.id \
     WHERE ra.user_id = $1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub user_id: Uuid,
    pub super_admin: bool,
    pub permissions: BTreeSet<Permission>,
}

impl Principal {
    pub fn has(&self, permission: Permission) -> bool {
        self.super_admin || self.permissions.contains(&permission)
    }

    pub fn has_all(&self, permissions: &BTreeSet<Permission>) -> bool {
        self.super_admin || permissions.is_subset(&self.permissions)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    MissingPermission,
    GrantsMore,
    SuperAdminOnly,
    TwoFactorRequired,
}

impl DenyReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingPermission => "missing_permission",
            Self::GrantsMore => "grants_more",
            Self::SuperAdminOnly => "super_admin_only",
            Self::TwoFactorRequired => "two_factor_required",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    Allowed(Principal),
    InvalidSession,
    Denied,
    TwoFactorRequired,
}

pub async fn grants(conn: &mut PgConnection, user_id: Uuid) -> sqlx::Result<Principal> {
    let rows: Vec<(bool, Option<String>)> = sqlx::query_as(GRANTS_SQL)
        .bind(user_id)
        .bind(SUPER_ADMIN_ROLE)
        .fetch_all(&mut *conn)
        .await?;
    let super_admin = rows.iter().any(|(is_super_admin, _)| *is_super_admin);
    let permissions = rows
        .iter()
        .filter_map(|(_, permission)| permission.as_deref())
        .filter_map(Permission::parse)
        .collect();
    Ok(Principal {
        user_id,
        super_admin,
        permissions,
    })
}

pub async fn load(conn: &mut PgConnection, user_id: Uuid) -> sqlx::Result<Option<Principal>> {
    let active: Option<Uuid> = sqlx::query_scalar(ACTIVE_SQL)
        .bind(user_id)
        .fetch_optional(&mut *conn)
        .await?;
    if active.is_none() {
        return Ok(None);
    }
    grants(conn, user_id).await.map(Some)
}

pub async fn check(
    pool: &PgPool,
    token_text: &str,
    permission: Permission,
    operation: &str,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<Check, AuthError> {
    let Some(session) = session::check(pool, token_text, now).await? else {
        return Ok(Check::InvalidSession);
    };
    let mut conn = pool.acquire().await?;
    mfa::start_grace(&mut *conn, session.user_id, now).await?;
    let Some(principal) = load(&mut conn, session.user_id).await? else {
        return Ok(Check::InvalidSession);
    };
    let overdue = mfa::state(&mut conn, &principal, now).await? == mfa::State::Overdue;
    let (reason, outcome) = if overdue {
        (DenyReason::TwoFactorRequired, Check::TwoFactorRequired)
    } else if principal.has(permission) {
        return Ok(Check::Allowed(principal));
    } else {
        (DenyReason::MissingPermission, Check::Denied)
    };
    record_denied(
        &mut *conn,
        principal.user_id,
        operation,
        permission,
        reason,
        ip,
    )
    .await?;
    Ok(outcome)
}

pub async fn record_denied<'e>(
    executor: impl PgExecutor<'e>,
    actor: Uuid,
    operation: &str,
    permission: Permission,
    reason: DenyReason,
    ip: Option<IpAddr>,
) -> sqlx::Result<i64> {
    audit::record(
        executor,
        &Entry::new(Actor::User(actor), audit::AUTHZ_DENIED)
            .details(json!({
                "operation": operation,
                "permission": permission.as_str(),
                "reason": reason.as_str(),
            }))
            .ip(ip),
    )
    .await
}
