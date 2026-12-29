// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::IpAddr;
use std::time::Instant;

use serde_json::{Value, json};
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgConnection, PgExecutor, PgPool, Postgres, Transaction};

use super::{Limits, Registered, Registry, Stopped};
use crate::audit::{self, Actor, Entry};
use crate::auth::AuthError;
use crate::auth::authz::{self, Check};
use crate::auth::permission::Permission;
use crate::jobs;

pub const MODULES_LOCK_NAMESPACE: i32 = 0x4154_4d4f;

const STORE_NEW_SQL: &str = "INSERT INTO modules (module_id, enabled, changed_at) \
     SELECT id, state, $3 FROM unnest($1::text[], $2::boolean[]) AS new (id, state) \
     ON CONFLICT (module_id) DO NOTHING";

const SAVE_SQL: &str = "INSERT INTO modules (module_id, enabled, changed_at, changed_by) \
     VALUES ($1, $2, $3, $4) \
     ON CONFLICT (module_id) DO UPDATE SET enabled = EXCLUDED.enabled, \
         changed_at = EXCLUDED.changed_at, changed_by = EXCLUDED.changed_by";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    NewInstall,
    Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    Done,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("invalid_session")]
    InvalidSession,
    #[error("missing_permission")]
    MissingPermission,
    #[error("two_factor_required")]
    TwoFactorRequired,
    #[error("unknown_module")]
    UnknownModule,
    #[error("missing_dependencies: {}", .0.join(" "))]
    MissingDependencies(Vec<&'static str>),
    #[error("needed_by: {}", .0.join(" "))]
    NeededBy(Vec<&'static str>),
    #[error("confirmation_required")]
    ConfirmationRequired,
    #[error("{0}")]
    Migration(Stopped),
    #[error("internal_error")]
    Internal,
}

impl From<sqlx::Error> for Refused {
    fn from(_: sqlx::Error) -> Self {
        Self::Internal
    }
}

impl From<AuthError> for Refused {
    fn from(_: AuthError) -> Self {
        Self::Internal
    }
}

struct Change {
    enabled: bool,
    user: Uuid,
    details: Value,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
}

impl Registry {
    pub async fn store_new<'e>(
        &self,
        executor: impl PgExecutor<'e>,
        arrival: Arrival,
        now: OffsetDateTime,
    ) -> sqlx::Result<()> {
        let (ids, states): (Vec<&str>, Vec<bool>) = self
            .modules()
            .iter()
            .map(|module| {
                let enabled = arrival == Arrival::NewInstall && module.info.enabled_by_default;
                (module.id, enabled)
            })
            .unzip();
        sqlx::query(STORE_NEW_SQL)
            .bind(ids)
            .bind(states)
            .bind(now)
            .execute(executor)
            .await?;
        Ok(())
    }

    pub async fn enabled<'e>(
        &self,
        executor: impl PgExecutor<'e>,
    ) -> sqlx::Result<Vec<&'static str>> {
        Ok(self.working(&turned_on(executor).await?))
    }

    pub async fn enable(
        &self,
        pool: &PgPool,
        token_text: &str,
        id: &str,
        confirmed: bool,
        ip: Option<IpAddr>,
        now: OffsetDateTime,
    ) -> Result<Changed, Refused> {
        let started = Instant::now();
        let asked = now;
        let mut now = now;
        let mut migrated: Vec<&str> = Vec::new();
        loop {
            let user = allowed(pool, token_text, audit::MODULE_ENABLE, ip, now).await?;
            let module = self.get(id).ok_or(Refused::UnknownModule)?;
            let mut tx = locked(pool).await?;
            let mut on = turned_on(&mut *tx).await?;

            let working = self.working(&on);
            let mut missing = self.needs(module.id);
            missing.retain(|needed| !working.contains(needed));
            if !missing.is_empty() {
                return Err(Refused::MissingDependencies(missing));
            }
            if working.contains(&module.id) {
                return Ok(Changed::Unchanged);
            }
            let outside = module.info.connects_outside();
            if outside && !confirmed {
                return Err(Refused::ConfirmationRequired);
            }

            on.push(module.id.to_string());
            let working = self.working(&on);
            if working.iter().all(|id| migrated.contains(id)) {
                let change = Change {
                    enabled: true,
                    user,
                    details: if outside {
                        json!({ "outside_confirmed": true })
                    } else {
                        json!({})
                    },
                    ip,
                    now,
                };
                save(&mut tx, module, change).await?;
                sqlx::query("SELECT pg_notify($1, '')")
                    .bind(jobs::CHANNEL)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                return Ok(Changed::Done);
            }
            tx.rollback().await?;
            self.migrate(&working, pool, Limits::default())
                .await
                .map_err(Refused::Migration)?;
            migrated = working;
            now = asked + started.elapsed();
        }
    }

    pub async fn disable(
        &self,
        pool: &PgPool,
        token_text: &str,
        id: &str,
        ip: Option<IpAddr>,
        now: OffsetDateTime,
    ) -> Result<Changed, Refused> {
        let user = allowed(pool, token_text, audit::MODULE_DISABLE, ip, now).await?;
        let module = self.get(id).ok_or(Refused::UnknownModule)?;
        let mut tx = locked(pool).await?;
        let on = turned_on(&mut *tx).await?;
        if !on.iter().any(|id| id == module.id) {
            return Ok(Changed::Unchanged);
        }
        let needed_by: Vec<&str> = self
            .modules()
            .iter()
            .map(|other| other.id)
            .filter(|other| on.iter().any(|id| id == other))
            .filter(|other| self.needs(other).contains(&module.id))
            .collect();
        if !needed_by.is_empty() {
            return Err(Refused::NeededBy(needed_by));
        }
        let change = Change {
            enabled: false,
            user,
            details: json!({}),
            ip,
            now,
        };
        save(&mut tx, module, change).await?;
        tx.commit().await?;
        Ok(Changed::Done)
    }

    pub(super) fn working(&self, on: &[String]) -> Vec<&'static str> {
        let mut working = Vec::new();
        for module in self.modules() {
            if on.iter().any(|id| id == module.id)
                && module.depends_on.iter().all(|id| working.contains(id))
            {
                working.push(module.id);
            }
        }
        working
    }

    pub(super) fn needs(&self, id: &str) -> Vec<&'static str> {
        let mut needed: Vec<&'static str> = Vec::new();
        for module in self.modules().iter().rev() {
            if module.id == id || needed.contains(&module.id) {
                needed.extend(module.depends_on);
            }
        }
        self.modules()
            .iter()
            .map(|module| module.id)
            .filter(|id| needed.contains(id))
            .collect()
    }
}

async fn allowed(
    pool: &PgPool,
    token_text: &str,
    operation: &str,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> Result<Uuid, Refused> {
    let permission = Permission::ModulesManage;
    match authz::check(pool, token_text, permission, operation, ip, now).await? {
        Check::Allowed(principal) => Ok(principal.user_id),
        Check::InvalidSession => Err(Refused::InvalidSession),
        Check::Denied => Err(Refused::MissingPermission),
        Check::TwoFactorRequired => Err(Refused::TwoFactorRequired),
    }
}

async fn locked(pool: &PgPool) -> sqlx::Result<Transaction<'static, Postgres>> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1, 0)")
        .bind(MODULES_LOCK_NAMESPACE)
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn turned_on<'e>(executor: impl PgExecutor<'e>) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar("SELECT module_id FROM modules WHERE enabled")
        .fetch_all(executor)
        .await
}

async fn save(conn: &mut PgConnection, module: &Registered, change: Change) -> sqlx::Result<()> {
    sqlx::query(SAVE_SQL)
        .bind(module.id)
        .bind(change.enabled)
        .bind(change.now)
        .bind(change.user)
        .execute(&mut *conn)
        .await?;
    let action = if change.enabled {
        audit::MODULE_ENABLE
    } else {
        audit::MODULE_DISABLE
    };
    audit::record(
        conn,
        &Entry::new(Actor::User(change.user), action)
            .target("module", module.id)
            .details(change.details)
            .ip(change.ip),
    )
    .await?;
    Ok(())
}
