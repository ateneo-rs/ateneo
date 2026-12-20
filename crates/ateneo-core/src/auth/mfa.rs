// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgConnection, PgExecutor};

use super::AuthError;
use super::authz::{Principal, SUPER_ADMIN_ROLE};
use super::permission::Permission;

pub const GRACE_DAYS: u32 = 7;

const DAY_SECONDS: u64 = 24 * 60 * 60;
const GRACE_SECONDS: i64 = 7 * 24 * 60 * 60;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    NotRequired,
    Enabled,
    Grace { days_left: u32 },
    Overdue,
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
    if enabled {
        return Ok(State::Enabled);
    }
    let Some(since) = since else {
        return Ok(State::Grace {
            days_left: GRACE_DAYS,
        });
    };
    let elapsed = (now - since).whole_seconds().max(0);
    let remaining = GRACE_SECONDS.checked_sub(elapsed).ok_or(AuthError::Clock)?;
    if remaining <= 0 {
        return Ok(State::Overdue);
    }
    let seconds = u64::try_from(remaining).map_err(|_| AuthError::Clock)?;
    let days_left = u32::try_from(seconds.div_ceil(DAY_SECONDS)).map_err(|_| AuthError::Clock)?;
    Ok(State::Grace { days_left })
}

fn sensitive_names() -> Vec<&'static str> {
    Permission::SENSITIVE
        .iter()
        .copied()
        .map(Permission::as_str)
        .collect()
}
