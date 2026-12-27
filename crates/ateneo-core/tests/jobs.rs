// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::time::Duration;

use ateneo_core::jobs::{self, Failure, Job, NewJob, Recovered};
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;

const MINUTE: u64 = 60;
const KIND: &str = "test.echo";
const FIRST: Uuid = Uuid::from_u128(1);
const SECOND: Uuid = Uuid::from_u128(2);

#[derive(Debug, PartialEq, sqlx::FromRow)]
struct Row {
    status: String,
    run_at: OffsetDateTime,
    attempts: i16,
    progress: i16,
    locked_at: Option<OffsetDateTime>,
    locked_by: Option<Uuid>,
    last_error: Option<String>,
    finished_at: Option<OffsetDateTime>,
}

fn at(seconds: u64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap() + Duration::from_secs(seconds)
}

async fn migrated(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
}

async fn add(pool: &PgPool, job: &NewJob<'_>) -> i64 {
    jobs::enqueue(pool, job, at(0)).await.unwrap().unwrap()
}

async fn claim(pool: &PgPool, worker: Uuid, now: OffsetDateTime) -> Option<Job> {
    jobs::claim(pool, worker, &[KIND], now).await.unwrap()
}

async fn row(pool: &PgPool, id: i64) -> Row {
    sqlx::query_as(
        "SELECT status, run_at, attempts, progress, locked_at, locked_by, last_error, finished_at \
         FROM jobs WHERE id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_new_job_waits_in_the_queue(pool: PgPool) {
    migrated(&pool).await;

    let id = add(&pool, &NewJob::new(KIND).payload(json!({ "file": 7 }))).await;

    let (kind, payload, max_attempts, created_at): (String, Value, i16, OffsetDateTime) =
        sqlx::query_as("SELECT kind, payload, max_attempts, created_at FROM jobs WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(kind, KIND);
    assert_eq!(payload, json!({ "file": 7 }));
    assert_eq!(max_attempts, 5);
    assert_eq!(created_at, at(0));
    assert_eq!(
        row(&pool, id).await,
        Row {
            status: "queued".into(),
            run_at: at(0),
            attempts: 0,
            progress: 0,
            locked_at: None,
            locked_by: None,
            last_error: None,
            finished_at: None,
        }
    );
}

#[sqlx::test(migrations = false)]
async fn the_table_rejects_inconsistent_jobs(pool: PgPool) {
    migrated(&pool).await;
    sqlx::query("INSERT INTO jobs (kind) VALUES ('text.extract')")
        .execute(&pool)
        .await
        .unwrap();

    for bad in [
        "INSERT INTO jobs (kind) VALUES ('')",
        "INSERT INTO jobs (kind) VALUES ('Text Extract')",
        "INSERT INTO jobs (kind, payload) VALUES ('test.echo', '[1]')",
        "INSERT INTO jobs (kind, unique_key) VALUES ('test.echo', '')",
        "INSERT INTO jobs (kind, max_attempts) VALUES ('test.echo', 0)",
        "INSERT INTO jobs (kind, attempts) VALUES ('test.echo', 6)",
        "INSERT INTO jobs (kind, progress) VALUES ('test.echo', 101)",
        "INSERT INTO jobs (kind, last_error) VALUES ('test.echo', 'ana@demo.edu')",
        "INSERT INTO jobs (kind, last_error) VALUES ('test.echo', 'No se pudo abrir')",
        "INSERT INTO jobs (kind, status) VALUES ('test.echo', 'paused')",
        "INSERT INTO jobs (kind, status) VALUES ('test.echo', 'running')",
        "INSERT INTO jobs (kind, status) VALUES ('test.echo', 'done')",
        "INSERT INTO jobs (kind, status) VALUES ('test.echo', 'failed')",
        "INSERT INTO jobs (kind, finished_at) VALUES ('test.echo', now())",
        "INSERT INTO jobs (kind, locked_at) VALUES ('test.echo', now())",
        "INSERT INTO jobs (kind, locked_at, locked_by) \
         VALUES ('test.echo', now(), gen_random_uuid())",
        "INSERT INTO jobs (kind, status, locked_at) VALUES ('test.echo', 'running', now())",
    ] {
        let err = sqlx::query(bad).execute(&pool).await.unwrap_err();
        let sqlx::Error::Database(err) = err else {
            panic!("{bad}: {err}");
        };
        assert!(err.is_check_violation(), "{bad}: {err}");
    }
}

#[sqlx::test(migrations = false)]
async fn claiming_locks_the_job_and_counts_an_attempt(pool: PgPool) {
    migrated(&pool).await;
    let id = add(&pool, &NewJob::new(KIND).payload(json!({ "file": 7 }))).await;

    let job = claim(&pool, FIRST, at(1)).await.unwrap();

    assert_eq!(
        job,
        Job {
            id,
            kind: KIND.into(),
            payload: json!({ "file": 7 }),
            attempts: 1,
            max_attempts: 5,
            worker: FIRST,
        }
    );
    let saved = row(&pool, id).await;
    assert_eq!(saved.status, "running");
    assert_eq!(saved.attempts, 1);
    assert_eq!(saved.locked_at, Some(at(1)));
    assert_eq!(saved.locked_by, Some(FIRST));
    assert_eq!(claim(&pool, SECOND, at(1)).await, None);
}

#[sqlx::test(migrations = false)]
async fn jobs_are_claimed_by_date_and_then_by_arrival(pool: PgPool) {
    migrated(&pool).await;
    let later = add(&pool, &NewJob::new(KIND).run_at(at(60))).await;
    let first = add(&pool, &NewJob::new(KIND)).await;
    let second = add(&pool, &NewJob::new(KIND)).await;

    assert_eq!(claim(&pool, FIRST, at(60)).await.unwrap().id, first);
    assert_eq!(claim(&pool, FIRST, at(60)).await.unwrap().id, second);
    assert_eq!(claim(&pool, FIRST, at(59)).await, None);
    assert_eq!(claim(&pool, FIRST, at(60)).await.unwrap().id, later);
}

#[sqlx::test(migrations = false)]
async fn a_worker_only_claims_the_kinds_it_knows(pool: PgPool) {
    migrated(&pool).await;
    add(&pool, &NewJob::new("other.task")).await;
    let known = add(&pool, &NewJob::new(KIND)).await;

    assert_eq!(jobs::claim(&pool, FIRST, &[], at(0)).await.unwrap(), None);
    assert_eq!(claim(&pool, FIRST, at(0)).await.unwrap().id, known);
    assert_eq!(claim(&pool, FIRST, at(0)).await, None);
    let both = jobs::claim(&pool, FIRST, &[KIND, "other.task"], at(0))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(both.kind, "other.task");
}

#[sqlx::test(migrations = false)]
async fn a_job_being_claimed_is_skipped_without_waiting(pool: PgPool) {
    migrated(&pool).await;
    let first = add(&pool, &NewJob::new(KIND)).await;
    let second = add(&pool, &NewJob::new(KIND)).await;
    let mut tx = pool.begin().await.unwrap();
    let held = jobs::claim(&mut *tx, FIRST, &[KIND], at(0))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.id, first);

    let other = tokio::time::timeout(Duration::from_secs(5), claim(&pool, SECOND, at(0)))
        .await
        .expect("the second worker waited for the first one")
        .unwrap();

    assert_eq!(other.id, second);
    tx.commit().await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_unique_key_allows_one_unfinished_job(pool: PgPool) {
    migrated(&pool).await;
    let daily = NewJob::new(KIND).unique_key("daily").max_attempts(2);
    add(&pool, &daily).await;
    assert_eq!(jobs::enqueue(&pool, &daily, at(0)).await.unwrap(), None);

    let job = claim(&pool, FIRST, at(0)).await.unwrap();
    assert_eq!(jobs::enqueue(&pool, &daily, at(0)).await.unwrap(), None);

    jobs::fail(&pool, &job, "test_error", at(0)).await.unwrap();
    assert_eq!(jobs::enqueue(&pool, &daily, at(0)).await.unwrap(), None);

    let job = claim(&pool, FIRST, at(MINUTE)).await.unwrap();
    jobs::fail(&pool, &job, "test_error", at(MINUTE))
        .await
        .unwrap();
    add(&pool, &daily).await;

    let job = claim(&pool, FIRST, at(MINUTE)).await.unwrap();
    assert!(jobs::finish(&pool, &job, at(MINUTE)).await.unwrap());
    add(&pool, &daily).await;
    add(&pool, &NewJob::new(KIND).unique_key("weekly")).await;
}

#[sqlx::test(migrations = false)]
async fn only_saved_jobs_are_announced(pool: PgPool) {
    migrated(&pool).await;
    let mut listener = PgListener::connect_with(&pool).await.unwrap();
    listener.listen(jobs::CHANNEL).await.unwrap();

    let mut tx = pool.begin().await.unwrap();
    jobs::enqueue(&mut *tx, &NewJob::new("test.undone"), at(0))
        .await
        .unwrap()
        .unwrap();
    tx.rollback().await.unwrap();
    let unique = NewJob::new("test.unique").unique_key("one");
    add(&pool, &unique).await;
    assert_eq!(jobs::enqueue(&pool, &unique, at(0)).await.unwrap(), None);
    add(&pool, &NewJob::new("test.last")).await;

    for expected in ["test.unique", "test.last"] {
        let notice = tokio::time::timeout(Duration::from_secs(5), listener.recv())
            .await
            .expect("the job was not announced")
            .unwrap();
        assert_eq!(notice.payload(), expected);
    }
}

#[sqlx::test(migrations = false)]
async fn a_finished_job_is_done(pool: PgPool) {
    migrated(&pool).await;
    let id = add(&pool, &NewJob::new(KIND)).await;
    let job = claim(&pool, FIRST, at(1)).await.unwrap();

    assert!(jobs::finish(&pool, &job, at(2)).await.unwrap());

    let saved = row(&pool, id).await;
    assert_eq!(saved.status, "done");
    assert_eq!(saved.progress, 100);
    assert_eq!(saved.locked_at, None);
    assert_eq!(saved.locked_by, None);
    assert_eq!(saved.finished_at, Some(at(2)));
    assert_eq!(claim(&pool, FIRST, at(3)).await, None);
}

#[sqlx::test(migrations = false)]
async fn a_failed_job_waits_longer_each_time_until_its_limit(pool: PgPool) {
    migrated(&pool).await;
    let id = add(&pool, &NewJob::new(KIND)).await;
    let mut now = at(0);

    for minutes in [1, 5, 30, 120] {
        let job = claim(&pool, FIRST, now).await.unwrap();
        let next = now + Duration::from_secs(minutes * MINUTE);

        let result = jobs::fail(&pool, &job, "test_error", now).await.unwrap();

        assert_eq!(result, Failure::Retry(next));
        let saved = row(&pool, id).await;
        assert_eq!(saved.status, "queued");
        assert_eq!(saved.run_at, next);
        assert_eq!(saved.locked_by, None);
        assert_eq!(saved.last_error.as_deref(), Some("test_error"));
        assert_eq!(saved.finished_at, None);
        assert_eq!(
            claim(&pool, FIRST, next - Duration::from_secs(1)).await,
            None
        );
        now = next;
    }

    let job = claim(&pool, FIRST, now).await.unwrap();
    assert_eq!(job.attempts, 5);
    let result = jobs::fail(&pool, &job, "last_error", now).await.unwrap();

    assert_eq!(result, Failure::Final);
    let saved = row(&pool, id).await;
    assert_eq!(saved.status, "failed");
    assert_eq!(saved.last_error.as_deref(), Some("last_error"));
    assert_eq!(saved.finished_at, Some(now));
    assert_eq!(claim(&pool, FIRST, at(1_000 * MINUTE)).await, None);
}

#[sqlx::test(migrations = false)]
async fn a_job_that_ends_well_keeps_its_last_error(pool: PgPool) {
    migrated(&pool).await;
    let id = add(&pool, &NewJob::new(KIND)).await;
    let job = claim(&pool, FIRST, at(0)).await.unwrap();
    jobs::fail(&pool, &job, "test_error", at(0)).await.unwrap();
    let job = claim(&pool, FIRST, at(MINUTE)).await.unwrap();

    assert!(jobs::finish(&pool, &job, at(MINUTE)).await.unwrap());

    let saved = row(&pool, id).await;
    assert_eq!(saved.status, "done");
    assert_eq!(saved.last_error.as_deref(), Some("test_error"));
}

#[sqlx::test(migrations = false)]
async fn progress_is_capped_and_starts_again_with_each_attempt(pool: PgPool) {
    migrated(&pool).await;
    let id = add(&pool, &NewJob::new(KIND)).await;
    let job = claim(&pool, FIRST, at(0)).await.unwrap();

    assert!(jobs::set_progress(&pool, &job, 40).await.unwrap());
    assert_eq!(row(&pool, id).await.progress, 40);
    assert!(jobs::set_progress(&pool, &job, 250).await.unwrap());
    assert_eq!(row(&pool, id).await.progress, 100);

    jobs::fail(&pool, &job, "test_error", at(0)).await.unwrap();
    claim(&pool, FIRST, at(MINUTE)).await.unwrap();
    assert_eq!(row(&pool, id).await.progress, 0);
}

#[sqlx::test(migrations = false)]
async fn a_released_job_returns_without_using_an_attempt(pool: PgPool) {
    migrated(&pool).await;
    let id = add(&pool, &NewJob::new(KIND).max_attempts(1)).await;
    let job = claim(&pool, FIRST, at(1)).await.unwrap();
    jobs::set_progress(&pool, &job, 40).await.unwrap();

    assert!(jobs::release(&pool, &job).await.unwrap());

    assert_eq!(
        row(&pool, id).await,
        Row {
            status: "queued".into(),
            run_at: at(0),
            attempts: 0,
            progress: 0,
            locked_at: None,
            locked_by: None,
            last_error: None,
            finished_at: None,
        }
    );
    assert_eq!(claim(&pool, SECOND, at(1)).await.unwrap().id, id);
}

#[sqlx::test(migrations = false)]
async fn a_job_without_news_for_five_minutes_returns_to_the_queue(pool: PgPool) {
    migrated(&pool).await;
    let id = add(&pool, &NewJob::new(KIND)).await;
    let job = claim(&pool, FIRST, at(0)).await.unwrap();
    assert!(jobs::renew(&pool, &job, at(MINUTE)).await.unwrap());

    let early = jobs::recover(&pool, at(6 * MINUTE - 1)).await.unwrap();
    assert_eq!(early, Recovered::default());
    assert_eq!(row(&pool, id).await.status, "running");

    let done = jobs::recover(&pool, at(6 * MINUTE)).await.unwrap();

    assert_eq!(
        done,
        Recovered {
            requeued: 1,
            failed: 0
        }
    );
    let saved = row(&pool, id).await;
    assert_eq!(saved.status, "queued");
    assert_eq!(saved.locked_at, None);
    assert_eq!(saved.locked_by, None);
    assert_eq!(saved.last_error.as_deref(), Some(jobs::WORKER_LOST));
    let again = claim(&pool, SECOND, at(6 * MINUTE)).await.unwrap();
    assert_eq!(again.attempts, 2);
}

#[sqlx::test(migrations = false)]
async fn a_job_that_always_loses_its_worker_ends_as_failed(pool: PgPool) {
    migrated(&pool).await;
    let id = add(&pool, &NewJob::new(KIND).max_attempts(1)).await;
    claim(&pool, FIRST, at(0)).await.unwrap();

    let done = jobs::recover(&pool, at(5 * MINUTE)).await.unwrap();

    assert_eq!(
        done,
        Recovered {
            requeued: 0,
            failed: 1
        }
    );
    let saved = row(&pool, id).await;
    assert_eq!(saved.status, "failed");
    assert_eq!(saved.last_error.as_deref(), Some(jobs::WORKER_LOST));
    assert_eq!(saved.finished_at, Some(at(5 * MINUTE)));
    assert_eq!(claim(&pool, SECOND, at(5 * MINUTE)).await, None);
}

#[sqlx::test(migrations = false)]
async fn a_worker_cannot_change_a_job_it_lost(pool: PgPool) {
    migrated(&pool).await;
    let now = at(5 * MINUTE);

    for next in [SECOND, FIRST] {
        let id = add(&pool, &NewJob::new(KIND)).await;
        let lost = claim(&pool, FIRST, at(0)).await.unwrap();
        jobs::recover(&pool, now).await.unwrap();
        let current = claim(&pool, next, now).await.unwrap();
        assert_eq!(current.id, id);
        let before = row(&pool, id).await;

        assert!(!jobs::renew(&pool, &lost, now).await.unwrap());
        assert!(!jobs::set_progress(&pool, &lost, 50).await.unwrap());
        assert!(!jobs::finish(&pool, &lost, now).await.unwrap());
        assert!(!jobs::release(&pool, &lost).await.unwrap());
        assert_eq!(
            jobs::fail(&pool, &lost, "test_error", now).await.unwrap(),
            Failure::Lost
        );
        let last = Job {
            max_attempts: 1,
            ..lost
        };
        assert_eq!(
            jobs::fail(&pool, &last, "test_error", now).await.unwrap(),
            Failure::Lost
        );

        assert_eq!(row(&pool, id).await, before);
        assert!(jobs::finish(&pool, &current, now).await.unwrap());
        assert!(!jobs::finish(&pool, &current, now).await.unwrap());
    }
}
