// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::time::Duration;

use ateneo_core::auth::session;
use ateneo_core::db::BATCH;
use ateneo_core::jobs::{self, Timing, Workers};
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{Connection, PgConnection, PgPool};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout};

const KIND: &str = "test.daily";
const WORKER: Uuid = Uuid::from_u128(1);
const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_mins(1);
const HOUR: Duration = Duration::from_hours(1);
const DAY: Duration = Duration::from_hours(24);
const LIMIT: Duration = Duration::from_secs(20);

const QUICK_REVIEW: Timing = Timing {
    review: Duration::from_millis(50),
    renew: HOUR,
    retry: Duration::from_millis(50),
    grace: LIMIT,
    cancel: LIMIT,
    database: LIMIT,
};

fn base() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap()
}

async fn migrated(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
}

async fn finished(pool: &PgPool, kind: &str, status: &str, at: OffsetDateTime) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO jobs (kind, unique_key, status, run_at, created_at, finished_at) \
         VALUES ($1, $1, $2, $3, $3, $3) RETURNING id",
    )
    .bind(kind)
    .bind(status)
    .bind(at)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn pending(pool: &PgPool, kind: &str) -> Vec<OffsetDateTime> {
    sqlx::query_scalar("SELECT run_at FROM jobs WHERE unique_key = $1 AND finished_at IS NULL")
        .bind(kind)
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn job_ids(pool: &PgPool) -> Vec<i64> {
    sqlx::query_scalar("SELECT id FROM jobs ORDER BY id")
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn wait_done(pool: &PgPool, kind: &str) -> OffsetDateTime {
    let started = Instant::now();
    loop {
        let done: Option<OffsetDateTime> =
            sqlx::query_scalar("SELECT max(finished_at) FROM jobs WHERE kind = $1")
                .bind(kind)
                .fetch_one(pool)
                .await
                .unwrap();
        if let Some(done) = done
            && !pending(pool, kind).await.is_empty()
        {
            return done;
        }
        assert!(started.elapsed() < LIMIT, "{kind} did not run");
        sleep(Duration::from_millis(10)).await;
    }
}

async fn user(pool: &PgPool) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO users (kind, display_name) VALUES ('staff', 'Persona de prueba') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn add_session(
    pool: &PgPool,
    user_id: Uuid,
    name: &str,
    seen: OffsetDateTime,
    expires: OffsetDateTime,
    revoked: Option<OffsetDateTime>,
) {
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, user_agent, created_at, authenticated_at, \
             last_seen_at, expires_at, revoked_at, revoke_reason) \
         VALUES (sha256(convert_to($2, 'UTF8')), $1, $2, $3, $3, $3, $4, $5, \
             CASE WHEN $5 IS NOT NULL THEN 'logout' END)",
    )
    .bind(user_id)
    .bind(name)
    .bind(seen)
    .bind(expires)
    .bind(revoked)
    .execute(pool)
    .await
    .unwrap();
}

async fn add_attempt(pool: &PgPool, name: &str, at: OffsetDateTime) {
    sqlx::query(
        "INSERT INTO login_attempts (occurred_at, email_hash, success, factor, reason) \
         VALUES ($1, sha256('correo'), false, 'password', $2)",
    )
    .bind(at)
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
}

async fn names(connection: &mut PgConnection) -> (Vec<String>, Vec<String>) {
    let sessions = sqlx::query_scalar("SELECT user_agent FROM sessions ORDER BY user_agent")
        .fetch_all(&mut *connection)
        .await
        .unwrap();
    let attempts = sqlx::query_scalar("SELECT reason FROM login_attempts ORDER BY reason")
        .fetch_all(&mut *connection)
        .await
        .unwrap();
    (sessions, attempts)
}

#[test]
fn the_periods_are_the_documented_ones() {
    assert_eq!(jobs::PERIOD, DAY);
    assert_eq!(jobs::DONE_RETENTION, 7 * DAY);
    assert_eq!(jobs::FAILED_RETENTION, 90 * DAY);
    assert_eq!(session::RETENTION, 90 * DAY);
    assert_eq!(BATCH, 1000);
}

#[sqlx::test(migrations = false)]
async fn a_daily_job_starts_at_once_when_it_never_ran(pool: PgPool) {
    migrated(&pool).await;

    assert!(jobs::schedule(&pool, KIND, base()).await.unwrap());
    assert_eq!(pending(&pool, KIND).await, vec![base()]);

    let job = jobs::claim(&pool, WORKER, &[KIND], base())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job.max_attempts, jobs::DEFAULT_MAX_ATTEMPTS);
}

#[sqlx::test(migrations = false)]
async fn the_next_run_waits_a_day_after_the_last_one_ended(pool: PgPool) {
    migrated(&pool).await;
    for status in ["done", "failed"] {
        sqlx::query("DELETE FROM jobs")
            .execute(&pool)
            .await
            .unwrap();
        finished(&pool, KIND, "done", base() - 2 * DAY).await;
        finished(&pool, KIND, status, base()).await;
        finished(&pool, "test.other", "done", base() + HOUR).await;

        assert!(
            jobs::schedule(&pool, KIND, base() + MINUTE).await.unwrap(),
            "{status}"
        );
        assert_eq!(pending(&pool, KIND).await, vec![base() + DAY], "{status}");

        let early = jobs::claim(&pool, WORKER, &[KIND], base() + DAY - SECOND).await;
        assert!(early.unwrap().is_none(), "{status}");
        let on_time = jobs::claim(&pool, WORKER, &[KIND], base() + DAY).await;
        assert!(on_time.unwrap().is_some(), "{status}");
    }
}

#[sqlx::test(migrations = false)]
async fn nothing_is_scheduled_while_one_waits_or_runs(pool: PgPool) {
    migrated(&pool).await;
    assert!(jobs::schedule(&pool, KIND, base()).await.unwrap());
    assert!(!jobs::schedule(&pool, KIND, base() + DAY).await.unwrap());

    let job = jobs::claim(&pool, WORKER, &[KIND], base())
        .await
        .unwrap()
        .unwrap();
    assert!(!jobs::schedule(&pool, KIND, base() + DAY).await.unwrap());

    jobs::fail(&pool, &job, "test_error", base()).await.unwrap();
    assert!(!jobs::schedule(&pool, KIND, base() + DAY).await.unwrap());
    assert_eq!(job_ids(&pool).await, vec![job.id]);
}

#[sqlx::test(migrations = false)]
async fn after_several_days_off_it_runs_only_once(pool: PgPool) {
    migrated(&pool).await;
    finished(&pool, KIND, "done", base()).await;
    assert!(jobs::schedule(&pool, KIND, base()).await.unwrap());

    let back = base() + 6 * DAY;
    assert!(!jobs::schedule(&pool, KIND, back).await.unwrap());
    let job = jobs::claim(&pool, WORKER, &[KIND], back)
        .await
        .unwrap()
        .unwrap();
    assert!(jobs::finish(&pool, &job, back).await.unwrap());
    assert!(jobs::schedule(&pool, KIND, back).await.unwrap());
    assert_eq!(pending(&pool, KIND).await, vec![back + DAY]);

    sqlx::query("DELETE FROM jobs WHERE finished_at IS NULL")
        .execute(&pool)
        .await
        .unwrap();
    let later = back + 6 * DAY;
    assert!(jobs::schedule(&pool, KIND, later).await.unwrap());
    assert_eq!(pending(&pool, KIND).await, vec![later]);
}

#[sqlx::test(migrations = false)]
async fn several_processes_schedule_only_one(pool: PgPool) {
    migrated(&pool).await;
    let mut schedules = JoinSet::new();
    for _ in 0..20 {
        let options = (*pool.connect_options()).clone();
        schedules.spawn(async move {
            let mut own = PgConnection::connect_with(&options).await.unwrap();
            let scheduled = jobs::schedule(&mut own, KIND, base()).await.unwrap();
            own.close().await.unwrap();
            scheduled
        });
    }
    let scheduled = schedules.join_all().await;

    assert_eq!(scheduled.iter().filter(|new| **new).count(), 1);
    assert_eq!(pending(&pool, KIND).await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_schedule_that_waits_for_another_process_does_not_repeat_it(pool: PgPool) {
    migrated(&pool).await;
    let mut first = pool.begin().await.unwrap();
    assert!(jobs::schedule(&mut *first, KIND, base()).await.unwrap());

    let other = pool.clone();
    let second = tokio::spawn(async move { jobs::schedule(&other, KIND, base()).await.unwrap() });
    sleep(Duration::from_millis(200)).await;
    assert!(!second.is_finished());
    first.commit().await.unwrap();

    assert!(!second.await.unwrap());
    assert_eq!(pending(&pool, KIND).await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_day_is_always_twenty_four_hours(pool: PgPool) {
    migrated(&pool).await;
    let before_the_change = OffsetDateTime::from_unix_timestamp(1_772_928_000).unwrap();
    finished(&pool, KIND, "done", before_the_change).await;
    let mut connection = pool.acquire().await.unwrap();
    sqlx::query("SET TIME ZONE 'America/New_York'")
        .execute(&mut *connection)
        .await
        .unwrap();

    assert!(
        jobs::schedule(&mut *connection, KIND, before_the_change)
            .await
            .unwrap()
    );
    assert_eq!(
        pending(&pool, KIND).await,
        vec![before_the_change + Duration::from_hours(24)]
    );
}

#[sqlx::test(migrations = false)]
async fn old_jobs_are_deleted_and_unfinished_ones_never(pool: PgPool) {
    migrated(&pool).await;
    let now = base();
    let old = now - 400 * DAY;
    let mut kept = Vec::new();
    for status in ["queued", "running"] {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO jobs (kind, status, run_at, created_at, locked_at, locked_by) \
             VALUES ($1, $2, $3, $3, CASE WHEN $2 = 'running' THEN $3 END, \
                 CASE WHEN $2 = 'running' THEN $4 END) RETURNING id",
        )
        .bind(KIND)
        .bind(status)
        .bind(old)
        .bind(WORKER)
        .fetch_one(&pool)
        .await
        .unwrap();
        kept.push(id);
    }
    kept.push(finished(&pool, KIND, "done", now - 6 * DAY).await);
    kept.push(finished(&pool, KIND, "done", now - 7 * DAY).await);
    finished(&pool, KIND, "done", now - 7 * DAY - SECOND).await;
    finished(&pool, KIND, "done", now - 8 * DAY).await;
    kept.push(finished(&pool, KIND, "failed", now - 8 * DAY).await);
    kept.push(finished(&pool, KIND, "failed", now - 89 * DAY).await);
    kept.push(finished(&pool, KIND, "failed", now - 90 * DAY).await);
    finished(&pool, KIND, "failed", now - 90 * DAY - SECOND).await;
    finished(&pool, KIND, "failed", now - 91 * DAY).await;

    let purged = jobs::purge(&pool, now).await.unwrap();

    assert_eq!((purged.done, purged.failed), (2, 2));
    assert_eq!(job_ids(&pool).await, kept);
    assert_eq!(
        jobs::purge(&pool, now).await.unwrap(),
        jobs::Purged::default()
    );
    assert_eq!(job_ids(&pool).await, kept);
}

#[sqlx::test(migrations = false)]
async fn both_purges_delete_the_same_sessions_and_attempts(pool: PgPool) {
    migrated(&pool).await;
    let user = user(&pool).await;
    let now = base();
    let cutoff = now - 90 * DAY;
    let idle = session::IDLE_TIMEOUT;
    let far = now + DAY;
    for (name, seen, expires, revoked) in [
        ("closed 89", now, far, Some(now - 89 * DAY)),
        ("closed 90", now, far, Some(cutoff)),
        ("closed 90 and a second", now, far, Some(cutoff - SECOND)),
        ("closed 91", now, far, Some(now - 91 * DAY)),
        ("expired 89", now, now - 89 * DAY, None),
        ("expired 91", now, now - 91 * DAY, None),
        ("idle 90", cutoff - idle, far, None),
        ("idle 90 and a second", cutoff - idle - SECOND, far, None),
        ("open", now, far, None),
    ] {
        add_session(&pool, user, name, seen, expires, revoked).await;
    }
    for (name, at) in [
        ("89", now - 89 * DAY),
        ("90", cutoff),
        ("90 and a second", cutoff - SECOND),
        ("91", now - 91 * DAY),
    ] {
        add_attempt(&pool, name, at).await;
    }

    let mut tx = pool.begin().await.unwrap();
    let by_login = session::purge(&mut tx, now).await.unwrap();
    let left_by_login = names(&mut tx).await;
    tx.rollback().await.unwrap();

    let by_job = session::purge_in_batches(&pool, now).await.unwrap();
    let left = names(&mut pool.acquire().await.unwrap()).await;

    assert_eq!((by_job.sessions, by_job.attempts), (4, 2));
    assert_eq!(by_job, by_login);
    assert_eq!(left, left_by_login);
    assert_eq!(
        left.0,
        ["closed 89", "closed 90", "expired 89", "idle 90", "open"]
    );
    assert_eq!(left.1, ["89", "90"]);
    assert_eq!(
        session::purge_in_batches(&pool, now).await.unwrap(),
        session::Purged::default()
    );
}

async fn fill(pool: &PgPool, old: OffsetDateTime, rows: i32) {
    let user = user(pool).await;
    for sql in [
        "INSERT INTO sessions (token_hash, user_id, last_seen_at, expires_at) \
         SELECT sha256(n::text::bytea), $2, $1, $1 FROM generate_series(1, $3) n",
        "INSERT INTO login_attempts (occurred_at, email_hash, user_id, success, factor) \
         SELECT $1, sha256(n::text::bytea), $2, true, 'password' FROM generate_series(1, $3) n",
        "INSERT INTO login_challenges (token_hash, user_id, created_at, expires_at) \
         SELECT sha256(n::text::bytea), $2, $1::timestamptz - interval '5 minutes', $1 \
         FROM generate_series(1, $3) n",
        "INSERT INTO jobs (kind, status, finished_at, payload) \
         SELECT 'test.old', s, $1, jsonb_build_object('user', $2::uuid) \
         FROM generate_series(1, $3) n, unnest(ARRAY['done', 'failed']) s",
    ] {
        sqlx::query(sql)
            .bind(old)
            .bind(user)
            .bind(rows)
            .execute(pool)
            .await
            .unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn every_table_is_purged_in_batches(pool: PgPool) {
    migrated(&pool).await;
    fill(&pool, base() - 100 * DAY, 2500).await;
    sqlx::raw_sql(
        "CREATE TABLE batches (id bigint GENERATED ALWAYS AS IDENTITY, tx text, name text, rows bigint); \
         CREATE FUNCTION note_batch() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN \
             INSERT INTO batches (tx, name, rows) \
             SELECT pg_current_xact_id()::text, TG_TABLE_NAME, count(*) FROM gone; \
             RETURN NULL; \
         END $$; \
         CREATE TRIGGER note AFTER DELETE ON sessions REFERENCING OLD TABLE AS gone \
             FOR EACH STATEMENT EXECUTE FUNCTION note_batch(); \
         CREATE TRIGGER note AFTER DELETE ON login_attempts REFERENCING OLD TABLE AS gone \
             FOR EACH STATEMENT EXECUTE FUNCTION note_batch(); \
         CREATE TRIGGER note AFTER DELETE ON login_challenges REFERENCING OLD TABLE AS gone \
             FOR EACH STATEMENT EXECUTE FUNCTION note_batch(); \
         CREATE TRIGGER note AFTER DELETE ON jobs REFERENCING OLD TABLE AS gone \
             FOR EACH STATEMENT EXECUTE FUNCTION note_batch();",
    )
    .execute(&pool)
    .await
    .unwrap();

    let access = session::purge_in_batches(&pool, base()).await.unwrap();
    let old = jobs::purge(&pool, base()).await.unwrap();

    assert_eq!(
        (access.sessions, access.attempts, access.challenges),
        (2500, 2500, 2500)
    );
    assert_eq!((old.done, old.failed), (2500, 2500));
    let batches: Vec<(String, i64)> = sqlx::query_as("SELECT name, rows FROM batches ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    let mut expected = Vec::new();
    for name in [
        "sessions",
        "login_attempts",
        "login_challenges",
        "jobs",
        "jobs",
    ] {
        for rows in [1000, 1000, 500] {
            expected.push((name.to_string(), rows));
        }
    }
    assert_eq!(batches, expected);
    let transactions: i64 = sqlx::query_scalar("SELECT count(DISTINCT tx) FROM batches")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(transactions, 15);
}

#[sqlx::test(migrations = false)]
async fn locked_rows_are_left_for_the_next_time(pool: PgPool) {
    migrated(&pool).await;
    fill(&pool, base() - 100 * DAY, 3).await;
    let mut other = pool.begin().await.unwrap();
    for sql in [
        "SELECT 1 FROM sessions LIMIT 1 FOR UPDATE",
        "SELECT 1 FROM login_attempts LIMIT 1 FOR UPDATE",
        "SELECT 1 FROM login_challenges LIMIT 1 FOR UPDATE",
        "SELECT 1 FROM jobs WHERE status = 'done' LIMIT 1 FOR UPDATE",
    ] {
        sqlx::query(sql).execute(&mut *other).await.unwrap();
    }

    let (access, old) = timeout(LIMIT, async {
        (
            session::purge_in_batches(&pool, base()).await.unwrap(),
            jobs::purge(&pool, base()).await.unwrap(),
        )
    })
    .await
    .expect("the purge waited for the locked rows");
    assert_eq!(
        (access.sessions, access.attempts, access.challenges),
        (2, 2, 2)
    );
    assert_eq!((old.done, old.failed), (2, 3));

    other.rollback().await.unwrap();
    let access = session::purge_in_batches(&pool, base()).await.unwrap();
    let old = jobs::purge(&pool, base()).await.unwrap();
    assert_eq!(
        (access.sessions, access.attempts, access.challenges),
        (1, 1, 1)
    );
    assert_eq!((old.done, old.failed), (1, 0));
}

#[sqlx::test(migrations = false)]
async fn the_workers_run_the_maintenance_and_schedule_the_next_day(pool: PgPool) {
    migrated(&pool).await;
    let now = OffsetDateTime::now_utc();
    fill(&pool, now - 100 * DAY, 3).await;
    let kept = finished(&pool, "test.recent", "done", now - DAY).await;
    let running = Workers::new(&pool)
        .timing(QUICK_REVIEW)
        .maintenance(&pool)
        .start()
        .unwrap();

    for kind in [jobs::PURGE_ACCESS, jobs::PURGE_JOBS] {
        let ended = wait_done(&pool, kind).await;
        assert_eq!(pending(&pool, kind).await, vec![ended + DAY], "{kind}");
    }
    sleep(Duration::from_millis(300)).await;
    running.stop().await;

    let kinds: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT kind, status, last_error FROM jobs WHERE id <> $1 ORDER BY id")
            .bind(kept)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(kinds.len(), 4, "{kinds:?}");
    assert!(kinds.iter().all(|(_, _, error)| error.is_none()));
    assert!(job_ids(&pool).await.contains(&kept));
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM sessions) + (SELECT count(*) FROM login_attempts) \
             + (SELECT count(*) FROM login_challenges)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test(migrations = false)]
async fn two_processes_never_leave_two_pending(pool: PgPool) {
    migrated(&pool).await;
    let start = || {
        Workers::new(&pool)
            .timing(QUICK_REVIEW)
            .maintenance(&pool)
            .start()
            .unwrap()
    };
    let (first, second) = (start(), start());

    for kind in [jobs::PURGE_ACCESS, jobs::PURGE_JOBS] {
        wait_done(&pool, kind).await;
    }
    sleep(Duration::from_millis(300)).await;
    first.stop().await;
    second.stop().await;

    for kind in [jobs::PURGE_ACCESS, jobs::PURGE_JOBS] {
        assert_eq!(pending(&pool, kind).await.len(), 1, "{kind}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_failed_purge_only_saves_its_code(pool: PgPool) {
    migrated(&pool).await;
    sqlx::query("ALTER TABLE login_attempts RENAME TO attempts_away")
        .execute(&pool)
        .await
        .unwrap();
    let running = Workers::new(&pool)
        .timing(QUICK_REVIEW)
        .maintenance(&pool)
        .start()
        .unwrap();

    wait_done(&pool, jobs::PURGE_JOBS).await;
    let started = Instant::now();
    loop {
        let (status, attempts, error): (String, i16, Option<String>) =
            sqlx::query_as("SELECT status, attempts, last_error FROM jobs WHERE kind = $1")
                .bind(jobs::PURGE_ACCESS)
                .fetch_one(&pool)
                .await
                .unwrap();
        if let Some(error) = error {
            assert_eq!(error, jobs::DATABASE_ERROR);
            assert_eq!((status.as_str(), attempts), ("queued", 1));
            break;
        }
        assert!(started.elapsed() < LIMIT, "the purge did not fail");
        sleep(Duration::from_millis(10)).await;
    }
    running.stop().await;
}
