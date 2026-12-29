// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Duration;

use serde_json::{Map, Value};
use sqlx::postgres::PgArguments;
use sqlx::query::Query;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{PgExecutor, Postgres};

pub const CHANNEL: &str = "ateneo_jobs";
pub const DEFAULT_MAX_ATTEMPTS: i16 = 5;
pub const LOCK_TIMEOUT: Duration = Duration::from_mins(5);
pub const WORKER_LOST: &str = "worker_lost";

const ENQUEUE_SQL: &str = "WITH job AS ( \
         INSERT INTO jobs (kind, payload, run_at, max_attempts, unique_key, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (unique_key) WHERE finished_at IS NULL DO NOTHING \
         RETURNING id, kind \
     ) \
     SELECT job.id FROM job CROSS JOIN LATERAL pg_notify($7, job.kind)";

const CLAIM_SQL: &str = "UPDATE jobs \
     SET status = 'running', attempts = attempts + 1, progress = 0, \
         locked_at = $3, locked_by = $1 \
     WHERE id = ( \
         SELECT id FROM jobs \
         WHERE status = 'queued' AND locked_at IS NULL AND run_at <= $3 AND kind = ANY($2) \
             AND (split_part(kind, '.', 1) <> 'module' OR EXISTS ( \
                 SELECT 1 FROM modules \
                 WHERE module_id = split_part(kind, '.', 2) AND enabled \
             )) \
         ORDER BY run_at, id \
         LIMIT 1 \
         FOR UPDATE SKIP LOCKED \
     ) \
     RETURNING id, kind, payload, attempts, max_attempts";

const RENEW_SQL: &str = "UPDATE jobs SET locked_at = $4 \
     WHERE id = $1 AND locked_by = $2 AND attempts = $3";

const PROGRESS_SQL: &str = "UPDATE jobs SET progress = $4 \
     WHERE id = $1 AND locked_by = $2 AND attempts = $3";

const FINISH_SQL: &str = "UPDATE jobs \
     SET status = 'done', progress = 100, finished_at = $4, \
         locked_at = NULL, locked_by = NULL \
     WHERE id = $1 AND locked_by = $2 AND attempts = $3";

const RETRY_SQL: &str = "UPDATE jobs \
     SET status = 'queued', run_at = $4, last_error = $5, \
         locked_at = NULL, locked_by = NULL \
     WHERE id = $1 AND locked_by = $2 AND attempts = $3";

const FAIL_SQL: &str = "UPDATE jobs \
     SET status = 'failed', finished_at = $4, last_error = $5, \
         locked_at = NULL, locked_by = NULL \
     WHERE id = $1 AND locked_by = $2 AND attempts = $3";

const RELEASE_SQL: &str = "UPDATE jobs \
     SET status = 'queued', attempts = attempts - 1, progress = 0, \
         locked_at = NULL, locked_by = NULL \
     WHERE id = $1 AND locked_by = $2 AND attempts = $3";

const RECOVER_SQL: &str = "UPDATE jobs \
     SET status = CASE WHEN attempts < max_attempts THEN 'queued' ELSE 'failed' END, \
         finished_at = CASE WHEN attempts < max_attempts THEN NULL ELSE $1 END, \
         last_error = $3, locked_at = NULL, locked_by = NULL \
     WHERE id IN ( \
         SELECT id FROM jobs \
         WHERE status = 'running' AND locked_at <= $2 \
         FOR UPDATE SKIP LOCKED \
     ) \
     RETURNING status = 'queued'";

#[derive(Debug, Clone, PartialEq)]
pub struct NewJob<'a> {
    kind: &'a str,
    payload: Value,
    run_at: Option<OffsetDateTime>,
    max_attempts: i16,
    unique_key: Option<&'a str>,
}

impl<'a> NewJob<'a> {
    pub fn new(kind: &'a str) -> Self {
        Self {
            kind,
            payload: Value::Object(Map::new()),
            run_at: None,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            unique_key: None,
        }
    }

    #[must_use]
    pub fn payload(mut self, payload: Value) -> Self {
        self.payload = payload;
        self
    }

    #[must_use]
    pub fn run_at(mut self, run_at: OffsetDateTime) -> Self {
        self.run_at = Some(run_at);
        self
    }

    #[must_use]
    pub fn max_attempts(mut self, max_attempts: i16) -> Self {
        self.max_attempts = max_attempts;
        self
    }

    #[must_use]
    pub fn unique_key(mut self, unique_key: &'a str) -> Self {
        self.unique_key = Some(unique_key);
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub payload: Value,
    pub attempts: i16,
    pub max_attempts: i16,
    pub worker: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Retry(OffsetDateTime),
    Final,
    Lost,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recovered {
    pub requeued: usize,
    pub failed: usize,
}

fn retry_delay(attempts: i16) -> Duration {
    match attempts {
        ..=1 => Duration::from_mins(1),
        2 => Duration::from_mins(5),
        3 => Duration::from_mins(30),
        _ => Duration::from_mins(120),
    }
}

fn held(sql: &'static str, job: &Job) -> Query<'static, Postgres, PgArguments> {
    sqlx::query(sql)
        .bind(job.id)
        .bind(job.worker)
        .bind(job.attempts)
}

async fn changed<'e>(
    executor: impl PgExecutor<'e>,
    query: Query<'static, Postgres, PgArguments>,
) -> sqlx::Result<bool> {
    Ok(query.execute(executor).await?.rows_affected() == 1)
}

pub async fn enqueue<'e>(
    executor: impl PgExecutor<'e>,
    job: &NewJob<'_>,
    now: OffsetDateTime,
) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(ENQUEUE_SQL)
        .bind(job.kind)
        .bind(&job.payload)
        .bind(job.run_at.unwrap_or(now))
        .bind(job.max_attempts)
        .bind(job.unique_key)
        .bind(now)
        .bind(CHANNEL)
        .fetch_optional(executor)
        .await
}

pub async fn claim<'e>(
    executor: impl PgExecutor<'e>,
    worker: Uuid,
    kinds: &[&str],
    now: OffsetDateTime,
) -> sqlx::Result<Option<Job>> {
    let claimed: Option<(i64, String, Value, i16, i16)> = sqlx::query_as(CLAIM_SQL)
        .bind(worker)
        .bind(kinds)
        .bind(now)
        .fetch_optional(executor)
        .await?;
    Ok(
        claimed.map(|(id, kind, payload, attempts, max_attempts)| Job {
            id,
            kind,
            payload,
            attempts,
            max_attempts,
            worker,
        }),
    )
}

pub async fn renew<'e>(
    executor: impl PgExecutor<'e>,
    job: &Job,
    now: OffsetDateTime,
) -> sqlx::Result<bool> {
    changed(executor, held(RENEW_SQL, job).bind(now)).await
}

pub async fn set_progress<'e>(
    executor: impl PgExecutor<'e>,
    job: &Job,
    percent: u8,
) -> sqlx::Result<bool> {
    let percent = i16::from(percent.min(100));
    changed(executor, held(PROGRESS_SQL, job).bind(percent)).await
}

pub async fn finish<'e>(
    executor: impl PgExecutor<'e>,
    job: &Job,
    now: OffsetDateTime,
) -> sqlx::Result<bool> {
    changed(executor, held(FINISH_SQL, job).bind(now)).await
}

pub async fn fail<'e>(
    executor: impl PgExecutor<'e>,
    job: &Job,
    code: &'static str,
    now: OffsetDateTime,
) -> sqlx::Result<Failure> {
    let (sql, date, result) = if job.attempts < job.max_attempts {
        let next = now + retry_delay(job.attempts);
        (RETRY_SQL, next, Failure::Retry(next))
    } else {
        (FAIL_SQL, now, Failure::Final)
    };
    let saved = changed(executor, held(sql, job).bind(date).bind(code)).await?;
    Ok(if saved { result } else { Failure::Lost })
}

pub async fn release<'e>(executor: impl PgExecutor<'e>, job: &Job) -> sqlx::Result<bool> {
    changed(executor, held(RELEASE_SQL, job)).await
}

pub async fn recover<'e>(
    executor: impl PgExecutor<'e>,
    now: OffsetDateTime,
) -> sqlx::Result<Recovered> {
    let requeued: Vec<bool> = sqlx::query_scalar(RECOVER_SQL)
        .bind(now)
        .bind(now - LOCK_TIMEOUT)
        .bind(WORKER_LOST)
        .fetch_all(executor)
        .await?;
    let total = requeued.len();
    let requeued = requeued.into_iter().filter(|queued| *queued).count();
    Ok(Recovered {
        requeued,
        failed: total - requeued,
    })
}
