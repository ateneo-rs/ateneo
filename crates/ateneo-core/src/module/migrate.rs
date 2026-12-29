// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Duration;

use sha2::{Digest, Sha256};
use sqlx::Connection;
use sqlx::postgres::{PgConnection, PgPool};
use tokio::time::timeout;

use super::{Migration, Registered, Registry, is_blank, is_code};
use crate::db::connect_once;

pub const MIGRATIONS_LOCK_NAMESPACE: i32 = 0x4154_4d4d;

const BEGIN_SQL: &str = "BEGIN ISOLATION LEVEL REPEATABLE READ";

const WAIT_SQL: &str = "SELECT set_config('lock_timeout', $1, false)";

const LIMITS_SQL: &str = "SELECT set_config('lock_timeout', $1, true), \
     set_config('statement_timeout', $2, true)";

const LOCK_SQL: &str = "SELECT pg_advisory_lock($1, 0)";

const APPLIED_SQL: &str =
    "SELECT version, checksum FROM module_migrations WHERE module_id = $1 ORDER BY version";

const LOAD_SQL: &str = "SELECT set_config('ateneo.migration', $1, true)";

const RUN_SQL: &str = "DO $$ BEGIN EXECUTE current_setting('ateneo.migration'); END $$";

const RECORD_SQL: &str = "INSERT INTO module_migrations (module_id, version, name, checksum) \
     VALUES ($1, $2, $3, $4)";

const OTHERS_SQL: &str = "WITH skipped AS ( \
         SELECT oid FROM pg_class \
         WHERE relnamespace = 'pg_toast'::regnamespace \
            OR (relnamespace = current_schema()::regnamespace AND starts_with(relname, $1)) \
     ), skipped_types AS ( \
         SELECT oid FROM pg_type \
         WHERE typrelid IN (SELECT oid FROM skipped) \
            OR (typnamespace = current_schema()::regnamespace \
                AND (starts_with(typname, $1) OR starts_with(typname, '_' || $1))) \
     ), others (item) AS ( \
         SELECT concat_ws(' ', 'class', oid, xmin) FROM pg_class \
         WHERE oid NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'column', attrelid, attnum, xmin) FROM pg_attribute \
         WHERE attrelid NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'default', oid, xmin) FROM pg_attrdef \
         WHERE adrelid NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'index', indexrelid, xmin) FROM pg_index \
         WHERE indrelid NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'sequence', seqrelid, xmin) FROM pg_sequence \
         WHERE seqrelid NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'parent', inhparent, inhrelid, xmin) FROM pg_inherits \
         WHERE inhparent NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'constraint', oid, xmin) FROM pg_constraint \
         WHERE conrelid NOT IN (SELECT oid FROM skipped) \
           AND contypid NOT IN (SELECT oid FROM skipped_types) \
         UNION ALL \
         SELECT concat_ws(' ', 'trigger', oid, xmin) FROM pg_trigger \
         WHERE tgrelid NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'rule', oid, xmin) FROM pg_rewrite \
         WHERE ev_class NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'policy', oid, xmin) FROM pg_policy \
         WHERE polrelid NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'statistics', oid, xmin) FROM pg_statistic_ext \
         WHERE stxrelid NOT IN (SELECT oid FROM skipped) \
         UNION ALL \
         SELECT concat_ws(' ', 'type', oid, xmin) FROM pg_type \
         WHERE oid NOT IN (SELECT oid FROM skipped_types) \
         UNION ALL \
         SELECT concat_ws(' ', 'label', oid, xmin) FROM pg_enum \
         WHERE enumtypid NOT IN (SELECT oid FROM skipped_types) \
         UNION ALL \
         SELECT concat_ws(' ', 'function', oid, xmin) FROM pg_proc \
         WHERE pronamespace <> current_schema()::regnamespace OR NOT starts_with(proname, $1) \
         UNION ALL \
         SELECT concat_ws(' ', 'schema', oid, xmin) FROM pg_namespace \
         UNION ALL \
         SELECT concat_ws(' ', 'extension', oid, xmin) FROM pg_extension \
         UNION ALL \
         SELECT concat_ws(' ', 'language', oid, xmin) FROM pg_language \
         UNION ALL \
         SELECT concat_ws(' ', 'operator', oid, xmin) FROM pg_operator \
         UNION ALL \
         SELECT concat_ws(' ', 'cast', oid, xmin) FROM pg_cast \
         WHERE castsource NOT IN (SELECT oid FROM skipped_types) \
           AND casttarget NOT IN (SELECT oid FROM skipped_types) \
         UNION ALL \
         SELECT concat_ws(' ', 'collation', oid, xmin) FROM pg_collation \
         UNION ALL \
         SELECT concat_ws(' ', 'search', oid, xmin) FROM pg_ts_config \
         UNION ALL \
         SELECT concat_ws(' ', 'dictionary', oid, xmin) FROM pg_ts_dict \
         UNION ALL \
         SELECT concat_ws(' ', 'event', oid, xmin) FROM pg_event_trigger \
         UNION ALL \
         SELECT concat_ws(' ', 'publication', oid, xmin) FROM pg_publication \
         UNION ALL \
         SELECT concat_ws(' ', 'privileges', oid, xmin) FROM pg_default_acl \
         UNION ALL \
         SELECT concat_ws(' ', 'rows', relid, n_tup_ins, n_tup_upd, n_tup_del) \
         FROM pg_stat_xact_user_tables \
         WHERE relid NOT IN (SELECT oid FROM skipped) AND n_tup_ins + n_tup_upd + n_tup_del > 0 \
     ) \
     SELECT sha256(convert_to(string_agg(item, ',' ORDER BY item COLLATE \"C\"), 'UTF8')) FROM others";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub wait: Duration,
    pub lock: Duration,
    pub migration: Duration,
    pub answer: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            wait: Duration::from_mins(1),
            lock: Duration::from_secs(10),
            migration: Duration::from_mins(5),
            answer: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    DependencyDisabled,
    ChangedMigration,
    UnknownMigration,
    MigrationFailed,
    ForeignChange,
    Timeout,
    Busy,
    DatabaseError,
}

impl Cause {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DependencyDisabled => "dependency_disabled",
            Self::ChangedMigration => "changed_migration",
            Self::UnknownMigration => "unknown_migration",
            Self::MigrationFailed => "migration_failed",
            Self::ForeignChange => "foreign_change",
            Self::Timeout => "timeout",
            Self::Busy => "busy",
            Self::DatabaseError => "database_error",
        }
    }

    fn of(err: &sqlx::Error) -> Self {
        let sqlx::Error::Database(database) = err else {
            return Self::DatabaseError;
        };
        match database.code().as_deref() {
            Some("57014") => Self::Timeout,
            Some("55P03") => Self::Busy,
            Some(code) if code.starts_with("57P") || code.starts_with("53") => Self::DatabaseError,
            _ => Self::MigrationFailed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{}: {} {}", cause.as_str(), module.unwrap_or("?"), version.unwrap_or(0))]
pub struct Stopped {
    pub module: Option<&'static str>,
    pub version: Option<i64>,
    pub cause: Cause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    pub module: &'static str,
    pub version: i64,
}

impl Registry {
    pub async fn migrate(
        &self,
        enabled: &[&str],
        pool: &PgPool,
        limits: Limits,
    ) -> Result<Vec<Applied>, Stopped> {
        let modules: Vec<&Registered> = self
            .modules()
            .iter()
            .filter(|module| enabled.contains(&module.id))
            .collect();
        for module in &modules {
            if !module.depends_on.iter().all(|id| enabled.contains(id)) {
                return Err(module.stopped(None, Cause::DependencyDisabled));
            }
        }
        if modules.is_empty() {
            return Ok(Vec::new());
        }

        let mut connection = connect_once(&pool.connect_options())
            .await
            .map_err(|_| general(Cause::DatabaseError))?;
        let result = migrate_all(&mut connection, &modules, limits).await;
        let _ = timeout(limits.answer, connection.close()).await;
        result
    }
}

impl Registered {
    fn stopped(&self, version: Option<i64>, cause: Cause) -> Stopped {
        Stopped {
            module: Some(self.id),
            version,
            cause,
        }
    }
}

fn general(cause: Cause) -> Stopped {
    Stopped {
        module: None,
        version: None,
        cause,
    }
}

async fn migrate_all(
    connection: &mut PgConnection,
    modules: &[&Registered],
    limits: Limits,
) -> Result<Vec<Applied>, Stopped> {
    timeout(limits.wait + limits.answer, lock(connection, limits.wait))
        .await
        .unwrap_or(Err(Cause::Timeout))
        .map_err(general)?;

    let mut pending = Vec::new();
    for module in modules {
        let done = timeout(limits.answer, applied(connection, module.id))
            .await
            .unwrap_or(Err(Cause::Timeout))
            .map_err(|cause| module.stopped(None, cause))?;
        for migration in review(module, &done)? {
            pending.push((*module, migration));
        }
    }

    let mut finished = Vec::with_capacity(pending.len());
    for (module, migration) in pending {
        let running = apply(connection, module.id, migration, limits);
        timeout(limits.migration + limits.answer, running)
            .await
            .unwrap_or(Err(Cause::Timeout))
            .map_err(|cause| module.stopped(Some(migration.version), cause))?;
        finished.push(Applied {
            module: module.id,
            version: migration.version,
        });
    }
    Ok(finished)
}

async fn lock(connection: &mut PgConnection, wait: Duration) -> Result<(), Cause> {
    sqlx::query(WAIT_SQL)
        .bind(milliseconds(wait))
        .execute(&mut *connection)
        .await
        .map_err(|err| Cause::of(&err))?;
    sqlx::query(LOCK_SQL)
        .bind(MIGRATIONS_LOCK_NAMESPACE)
        .execute(connection)
        .await
        .map_err(|err| Cause::of(&err))?;
    Ok(())
}

async fn applied(
    connection: &mut PgConnection,
    module: &str,
) -> Result<Vec<(i64, Vec<u8>)>, Cause> {
    sqlx::query_as(APPLIED_SQL)
        .bind(module)
        .fetch_all(connection)
        .await
        .map_err(|_| Cause::DatabaseError)
}

fn review(module: &Registered, done: &[(i64, Vec<u8>)]) -> Result<&'static [Migration], Stopped> {
    let mut pending = module.migrations;
    for (version, checksum) in done {
        let Some((migration, rest)) = pending.split_first() else {
            return Err(module.stopped(Some(*version), Cause::UnknownMigration));
        };
        if migration.version != *version || sum(&unix_lines(migration.sql)) != *checksum {
            return Err(module.stopped(Some(*version), Cause::ChangedMigration));
        }
        pending = rest;
    }
    Ok(pending)
}

async fn apply(
    connection: &mut PgConnection,
    module: &str,
    migration: &Migration,
    limits: Limits,
) -> Result<(), Cause> {
    let sql = unix_lines(migration.sql);
    let prefix = format!("mod_{module}_");
    let mut tx = connection
        .begin_with(BEGIN_SQL)
        .await
        .map_err(|_| Cause::DatabaseError)?;
    let before = others(&mut tx, &prefix).await?;
    sqlx::query(LIMITS_SQL)
        .bind(milliseconds(limits.lock))
        .bind(milliseconds(limits.migration))
        .execute(&mut *tx)
        .await
        .map_err(|_| Cause::DatabaseError)?;
    sqlx::query(LOAD_SQL)
        .bind(&sql)
        .execute(&mut *tx)
        .await
        .map_err(|_| Cause::DatabaseError)?;
    sqlx::query(RUN_SQL)
        .execute(&mut *tx)
        .await
        .map_err(|err| Cause::of(&err))?;
    sqlx::query("RESET ALL")
        .execute(&mut *tx)
        .await
        .map_err(|_| Cause::DatabaseError)?;
    if others(&mut tx, &prefix).await? != before {
        return Err(Cause::ForeignChange);
    }
    sqlx::query(RECORD_SQL)
        .bind(module)
        .bind(migration.version)
        .bind(migration.name)
        .bind(sum(&sql))
        .execute(&mut *tx)
        .await
        .map_err(|_| Cause::DatabaseError)?;
    tx.commit().await.map_err(|err| Cause::of(&err))
}

async fn others(connection: &mut PgConnection, prefix: &str) -> Result<Vec<u8>, Cause> {
    sqlx::query_scalar(OTHERS_SQL)
        .bind(prefix)
        .fetch_one(connection)
        .await
        .map_err(|_| Cause::DatabaseError)
}

fn unix_lines(sql: &str) -> String {
    sql.replace("\r\n", "\n")
}

fn sum(sql: &str) -> Vec<u8> {
    Sha256::digest(sql).to_vec()
}

fn milliseconds(limit: Duration) -> String {
    limit.as_millis().to_string()
}

pub(super) fn are_valid(migrations: &[Migration]) -> bool {
    (1..).zip(migrations).all(|(version, migration)| {
        migration.version == version && is_code(migration.name) && !is_blank(migration.sql)
    })
}
