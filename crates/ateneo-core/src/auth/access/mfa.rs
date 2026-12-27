// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgConnection, PgExecutor};

use super::authz::{Principal, SUPER_ADMIN_ROLE};
use super::permission::Permission;
use crate::auth::AuthError;

pub const GRACE_DAYS: u32 = 7;

const DAY_SECONDS: u64 = 24 * 60 * 60;
const GRACE_SECONDS: u64 = 7 * DAY_SECONDS;

const SENSITIVE_SQL: &str = "SELECT EXISTS (SELECT 1 FROM role_assignments ra \
     JOIN roles r ON r.id = ra.role_id \
     LEFT JOIN role_permissions rp ON rp.role_id = r.id \
     WHERE ra.user_id = $1 AND (r.key = $2 OR rp.permission = ANY($3)))";

const START_SQL: &str = "UPDATE users SET mfa_required_since = $4 \
     WHERE id = $1 AND (mfa_required_since IS NULL OR mfa_required_since > $4) \
       AND EXISTS (SELECT 1 FROM role_assignments ra \
         JOIN roles r ON r.id = ra.role_id \
         LEFT JOIN role_permissions rp ON rp.role_id = r.id \
         WHERE ra.user_id = $1 AND (r.key = $2 OR rp.permission = ANY($3)))";

const RESTART_SQL: &str = "UPDATE users SET mfa_required_since = $4 \
     WHERE id = $1 \
       AND EXISTS (SELECT 1 FROM role_assignments ra \
         JOIN roles r ON r.id = ra.role_id \
         LEFT JOIN role_permissions rp ON rp.role_id = r.id \
         WHERE ra.user_id = $1 AND (r.key = $2 OR rp.permission = ANY($3)))";

const CLEAR_SQL: &str = "UPDATE users SET mfa_required_since = NULL \
     WHERE id = $1 AND mfa_required_since IS NOT NULL \
       AND NOT EXISTS (SELECT 1 FROM role_assignments ra \
         JOIN roles r ON r.id = ra.role_id \
         LEFT JOIN role_permissions rp ON rp.role_id = r.id \
         WHERE ra.user_id = $1 AND (r.key = $2 OR rp.permission = ANY($3)))";

const HOLDERS_SQL: &str = "SELECT user_id FROM role_assignments WHERE role_id = $1";

const STATE_SQL: &str = "SELECT u.mfa_required_since, \
            EXISTS (SELECT 1 FROM user_totp t \
                    WHERE t.user_id = u.id AND t.confirmed_at IS NOT NULL) \
     FROM users u WHERE u.id = $1";

const REQUIRED_SQL: &str = "SELECT u.id, u.display_name, e.email, \
            EXISTS (SELECT 1 FROM role_assignments ra JOIN roles r ON r.id = ra.role_id \
                    WHERE ra.user_id = u.id AND r.key = $1), \
            u.mfa_required_since, \
            EXISTS (SELECT 1 FROM user_totp t \
                    WHERE t.user_id = u.id AND t.confirmed_at IS NOT NULL) \
     FROM users u \
     LEFT JOIN user_emails e ON e.user_id = u.id AND e.is_primary \
     WHERE u.status = 'active' \
       AND EXISTS (SELECT 1 FROM role_assignments ra \
         JOIN roles r ON r.id = ra.role_id \
         LEFT JOIN role_permissions rp ON rp.role_id = r.id \
         WHERE ra.user_id = u.id AND (r.key = $1 OR rp.permission = ANY($2))) \
     ORDER BY lower(e.email), u.id";

type RequiredRow = (
    Uuid,
    String,
    Option<String>,
    bool,
    Option<OffsetDateTime>,
    bool,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    NotRequired,
    Enabled,
    Grace { days_left: u32 },
    Overdue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredAccount {
    pub user_id: Uuid,
    pub display_name: String,
    pub email: Option<String>,
    pub super_admin: bool,
    pub state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Summary {
    pub required: usize,
    pub enabled: usize,
    pub grace: usize,
    pub overdue: usize,
}

pub fn requires(principal: &Principal) -> bool {
    principal.super_admin
        || principal
            .permissions
            .iter()
            .any(|permission| permission.is_sensitive())
}

pub async fn is_sensitive<'e>(executor: impl PgExecutor<'e>, user_id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(SENSITIVE_SQL)
        .bind(user_id)
        .bind(SUPER_ADMIN_ROLE)
        .bind(sensitive_names())
        .fetch_one(executor)
        .await
}

pub async fn start_grace<'e>(
    executor: impl PgExecutor<'e>,
    user_id: Uuid,
    now: OffsetDateTime,
) -> sqlx::Result<bool> {
    let done = sqlx::query(START_SQL)
        .bind(user_id)
        .bind(SUPER_ADMIN_ROLE)
        .bind(sensitive_names())
        .bind(now)
        .execute(executor)
        .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn restart_grace<'e>(
    executor: impl PgExecutor<'e>,
    user_id: Uuid,
    now: OffsetDateTime,
) -> sqlx::Result<bool> {
    let done = sqlx::query(RESTART_SQL)
        .bind(user_id)
        .bind(SUPER_ADMIN_ROLE)
        .bind(sensitive_names())
        .bind(now)
        .execute(executor)
        .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn recompute(
    conn: &mut PgConnection,
    user_id: Uuid,
    now: OffsetDateTime,
) -> sqlx::Result<()> {
    start_grace(&mut *conn, user_id, now).await?;
    sqlx::query(CLEAR_SQL)
        .bind(user_id)
        .bind(SUPER_ADMIN_ROLE)
        .bind(sensitive_names())
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn recompute_role(
    conn: &mut PgConnection,
    role_id: Uuid,
    now: OffsetDateTime,
) -> sqlx::Result<()> {
    let holders: Vec<Uuid> = sqlx::query_scalar(HOLDERS_SQL)
        .bind(role_id)
        .fetch_all(&mut *conn)
        .await?;
    for user_id in holders {
        recompute(conn, user_id, now).await?;
    }
    Ok(())
}

pub async fn state(
    conn: &mut PgConnection,
    principal: &Principal,
    now: OffsetDateTime,
) -> Result<State, AuthError> {
    if !requires(principal) {
        return Ok(State::NotRequired);
    }
    let row: Option<(Option<OffsetDateTime>, bool)> = sqlx::query_as(STATE_SQL)
        .bind(principal.user_id)
        .fetch_optional(&mut *conn)
        .await?;
    let Some((since, enabled)) = row else {
        return Ok(State::Overdue);
    };
    Ok(classify(since, enabled, now))
}

pub async fn required_accounts<'e>(
    executor: impl PgExecutor<'e>,
    now: OffsetDateTime,
) -> sqlx::Result<Vec<RequiredAccount>> {
    let rows: Vec<RequiredRow> = sqlx::query_as(REQUIRED_SQL)
        .bind(SUPER_ADMIN_ROLE)
        .bind(sensitive_names())
        .fetch_all(executor)
        .await?;
    Ok(rows
        .into_iter()
        .map(
            |(user_id, display_name, email, super_admin, since, enabled)| RequiredAccount {
                user_id,
                display_name,
                email,
                super_admin,
                state: classify(since, enabled, now),
            },
        )
        .collect())
}

pub fn summary(accounts: &[RequiredAccount]) -> Summary {
    let count = |wanted: fn(&State) -> bool| {
        accounts
            .iter()
            .filter(|account| wanted(&account.state))
            .count()
    };
    Summary {
        required: accounts.len(),
        enabled: count(|state| matches!(state, State::Enabled)),
        grace: count(|state| matches!(state, State::Grace { .. })),
        overdue: count(|state| matches!(state, State::Overdue)),
    }
}

fn classify(since: Option<OffsetDateTime>, enabled: bool, now: OffsetDateTime) -> State {
    if enabled {
        return State::Enabled;
    }
    let Some(since) = since else {
        return State::Grace {
            days_left: GRACE_DAYS,
        };
    };
    let elapsed = u64::try_from((now - since).whole_seconds()).unwrap_or(0);
    match GRACE_SECONDS.checked_sub(elapsed) {
        Some(remaining) if remaining > 0 => State::Grace {
            days_left: u32::try_from(remaining.div_ceil(DAY_SECONDS)).unwrap_or(GRACE_DAYS),
        },
        _ => State::Overdue,
    }
}

fn sensitive_names() -> Vec<&'static str> {
    Permission::SENSITIVE
        .iter()
        .copied()
        .map(Permission::as_str)
        .collect()
}
