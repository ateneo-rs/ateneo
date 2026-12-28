// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Duration;

use sqlx::types::time::OffsetDateTime;
use sqlx::{PgExecutor, PgPool};

use super::worker::Workers;
use crate::auth::session;
use crate::db::{BATCH, delete_in_batches};

pub const PERIOD: Duration = Duration::from_hours(24);
pub const DONE_RETENTION: Duration = Duration::from_hours(7 * 24);
pub const FAILED_RETENTION: Duration = Duration::from_hours(90 * 24);
pub const PURGE_ACCESS: &str = "auth.purge";
pub const PURGE_JOBS: &str = "jobs.purge";
pub const DATABASE_ERROR: &str = "database_error";

const SCHEDULE_SQL: &str = "INSERT INTO jobs (kind, unique_key, run_at, created_at) \
     SELECT $1, $1, \
         greatest($2, ( \
             SELECT max(finished_at) + make_interval(secs => $3) FROM jobs WHERE unique_key = $1 \
         )), \
         $2 \
     WHERE NOT EXISTS (SELECT 1 FROM jobs WHERE unique_key = $1 AND finished_at IS NULL) \
     ON CONFLICT (unique_key) WHERE finished_at IS NULL DO NOTHING";

const PURGE_SQL: &str = "DELETE FROM jobs \
     WHERE id = ANY(ARRAY( \
         SELECT id FROM jobs \
         WHERE status = $1 AND finished_at < $2 \
         ORDER BY finished_at \
         LIMIT $3 \
         FOR UPDATE SKIP LOCKED \
     ))";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Purged {
    pub done: u64,
    pub failed: u64,
}

pub async fn schedule<'e>(
    executor: impl PgExecutor<'e>,
    kind: &str,
    now: OffsetDateTime,
) -> sqlx::Result<bool> {
    let done = sqlx::query(SCHEDULE_SQL)
        .bind(kind)
        .bind(now)
        .bind(PERIOD.as_secs_f64())
        .execute(executor)
        .await?;
    Ok(done.rows_affected() == 1)
}

pub async fn purge(pool: &PgPool, now: OffsetDateTime) -> sqlx::Result<Purged> {
    let delete = |status: &'static str, retention: Duration| {
        delete_in_batches(pool, move || {
            sqlx::query(PURGE_SQL)
                .bind(status)
                .bind(now - retention)
                .bind(i64::from(BATCH))
        })
    };
    Ok(Purged {
        done: delete("done", DONE_RETENTION).await?,
        failed: delete("failed", FAILED_RETENTION).await?,
    })
}

impl Workers {
    #[must_use]
    pub fn maintenance(self, pool: &PgPool) -> Self {
        let (access, jobs) = (pool.clone(), pool.clone());
        self.daily(PURGE_ACCESS, move |_| {
            let pool = access.clone();
            async move { saved(session::purge_in_batches(&pool, OffsetDateTime::now_utc()).await) }
        })
        .daily(PURGE_JOBS, move |_| {
            let pool = jobs.clone();
            async move { saved(purge(&pool, OffsetDateTime::now_utc()).await) }
        })
    }
}

fn saved<T>(result: sqlx::Result<T>) -> Result<(), &'static str> {
    result.map(drop).map_err(|_| DATABASE_ERROR)
}
