// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use ateneo_core::jobs::{self, Job, NewJob, Running, Task, Timing, Workers};
use sqlx::postgres::PgPoolOptions;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool};
use tokio::sync::Semaphore;
use tokio::time::{Instant, sleep};

const KIND: &str = "test.echo";
const HELD: &str = "test.held";
const OTHER: Uuid = Uuid::from_u128(1);
const HOUR: Duration = Duration::from_hours(1);
const SHORT: Duration = Duration::from_millis(50);
const LIMIT: Duration = Duration::from_secs(20);

const ONLY_NOTICES: Timing = Timing {
    review: HOUR,
    renew: HOUR,
    retry: SHORT,
    grace: LIMIT,
    cancel: LIMIT,
    database: LIMIT,
};

#[derive(Clone)]
struct Gate {
    open: Arc<Semaphore>,
    active: Arc<AtomicUsize>,
    most: Arc<AtomicUsize>,
    dropped: Arc<AtomicBool>,
}

struct Guard(Gate);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
        self.0.dropped.store(true, Ordering::SeqCst);
    }
}

impl Gate {
    fn new() -> Self {
        Self {
            open: Arc::new(Semaphore::new(0)),
            active: Arc::default(),
            most: Arc::default(),
            dropped: Arc::default(),
        }
    }

    async fn pass(self) -> Result<(), &'static str> {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(active, Ordering::SeqCst);
        let guard = Guard(self.clone());
        self.open.acquire().await.unwrap().forget();
        drop(guard);
        Ok(())
    }

    fn active(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Default)]
struct Busy {
    runs: Arc<AtomicUsize>,
    finish: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
}

impl Busy {
    fn block(&self) {
        self.runs.fetch_add(1, Ordering::SeqCst);
        let started = Instant::now();
        while !self.finish.load(Ordering::SeqCst) && started.elapsed() < LIMIT {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.ended.store(true, Ordering::SeqCst);
    }

    fn start(&self, pool: &PgPool, timing: Timing) -> Running {
        let busy = self.clone();
        Workers::new(pool)
            .timing(timing)
            .handle(KIND, |_| async { Ok(()) })
            .handle(HELD, move |_| {
                let busy = busy.clone();
                async move {
                    busy.block();
                    Ok(())
                }
            })
            .start()
            .unwrap()
    }
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

async fn migrated(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
}

async fn add(pool: &PgPool, kind: &str) -> i64 {
    jobs::enqueue(pool, &NewJob::new(kind), now())
        .await
        .unwrap()
        .unwrap()
}

fn start(pool: &PgPool, gate: &Gate, timing: Timing) -> Running {
    let gate = gate.clone();
    Workers::new(pool)
        .timing(timing)
        .handle(KIND, |_| async { Ok(()) })
        .handle(HELD, move |_| gate.clone().pass())
        .start()
        .unwrap()
}

async fn state(pool: &PgPool, id: i64) -> (String, i16, Option<String>) {
    sqlx::query_as("SELECT status, attempts, last_error FROM jobs WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn wait_status(pool: &PgPool, id: i64, status: &str) {
    let started = Instant::now();
    loop {
        let current = state(pool, id).await;
        if current.0 == status {
            return;
        }
        assert!(started.elapsed() < LIMIT, "{status}: {current:?}");
        sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_for(what: &str, ready: impl Fn() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(started.elapsed() < LIMIT, "{what}");
        sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_failure(pool: &PgPool, id: i64, code: &str) {
    let started = Instant::now();
    loop {
        let current = state(pool, id).await;
        if current == ("queued".into(), 1, Some(code.into())) {
            return;
        }
        assert!(started.elapsed() < LIMIT, "{code}: {current:?}");
        sleep(Duration::from_millis(10)).await;
    }
}

async fn connections(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity \
         WHERE datname = current_database() AND application_name = $1",
    )
    .bind(jobs::APPLICATION_NAME)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn allow_connections(admin: &mut PgConnection, database: &str, allowed: bool) {
    let sql = format!("ALTER DATABASE \"{database}\" WITH ALLOW_CONNECTIONS {allowed}");
    sqlx::query(AssertSqlSafe(sql))
        .execute(admin)
        .await
        .unwrap();
}

async fn wait_listener(pool: &PgPool, previous: i32) -> i32 {
    let started = Instant::now();
    loop {
        let listener: Option<i32> = sqlx::query_scalar(
            "SELECT pid FROM pg_stat_activity \
             WHERE datname = current_database() AND application_name = $1 \
             AND query LIKE 'LISTEN%' AND pid <> $2",
        )
        .bind(jobs::APPLICATION_NAME)
        .bind(previous)
        .fetch_optional(pool)
        .await
        .unwrap();
        if let Some(pid) = listener {
            return pid;
        }
        assert!(started.elapsed() < LIMIT, "nobody is listening");
        sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_renewal(pool: &PgPool, id: i64) {
    let claimed: OffsetDateTime = sqlx::query_scalar("SELECT locked_at FROM jobs WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    let started = Instant::now();
    loop {
        let renewed: Option<bool> =
            sqlx::query_scalar("SELECT locked_at > $2 FROM jobs WHERE id = $1")
                .bind(id)
                .bind(claimed + 2 * SHORT)
                .fetch_one(pool)
                .await
                .unwrap();
        if renewed == Some(true) {
            return;
        }
        assert!(started.elapsed() < LIMIT, "the lock was not renewed");
        sleep(Duration::from_millis(10)).await;
    }
}

#[test]
fn the_default_times_are_the_documented_ones() {
    assert_eq!(jobs::PARALLEL, 2);
    assert_eq!(jobs::CONNECTIONS, 3);
    assert_eq!(
        Timing::default(),
        Timing {
            review: Duration::from_secs(30),
            renew: Duration::from_mins(1),
            retry: Duration::from_secs(5),
            grace: Duration::from_secs(30),
            cancel: Duration::from_secs(5),
            database: Duration::from_secs(5),
        }
    );
}

#[sqlx::test(migrations = false)]
async fn new_jobs_start_as_soon_as_they_are_announced(pool: PgPool) {
    migrated(&pool).await;
    let waiting = add(&pool, KIND).await;
    let running = start(&pool, &Gate::new(), ONLY_NOTICES);
    wait_status(&pool, waiting, "done").await;

    for _ in 0..5 {
        let id = add(&pool, KIND).await;
        wait_status(&pool, id, "done").await;
    }

    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn at_most_two_jobs_run_at_the_same_time(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let mut ids = Vec::new();
    for _ in 0..5 {
        ids.push(add(&pool, HELD).await);
    }
    let running = start(&pool, &gate, ONLY_NOTICES);

    wait_for("two jobs running", || gate.active() == 2).await;
    sleep(Duration::from_millis(200)).await;
    assert_eq!(gate.active(), 2);
    assert_eq!(state(&pool, ids[2]).await.0, "queued");

    gate.open.add_permits(ids.len());
    for id in ids {
        wait_status(&pool, id, "done").await;
    }
    assert_eq!(gate.most.load(Ordering::SeqCst), 2);
    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn a_slow_job_does_not_block_the_others(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let slow = add(&pool, HELD).await;
    let running = start(&pool, &gate, ONLY_NOTICES);
    wait_for("the slow job", || gate.active() == 1).await;

    for _ in 0..5 {
        let id = add(&pool, KIND).await;
        wait_status(&pool, id, "done").await;
    }
    assert_eq!(gate.active(), 1);
    assert_eq!(state(&pool, slow).await.0, "running");

    gate.open.add_permits(1);
    running.stop().await;
    assert_eq!(state(&pool, slow).await.0, "done");
}

#[sqlx::test(migrations = false)]
async fn a_job_that_blocks_its_thread_keeps_its_lock_and_runs_once(pool: PgPool) {
    migrated(&pool).await;
    let busy = Busy::default();
    let id = add(&pool, HELD).await;
    let running = busy.start(
        &pool,
        Timing {
            renew: SHORT,
            review: SHORT,
            ..ONLY_NOTICES
        },
    );
    wait_for("the job", || busy.runs.load(Ordering::SeqCst) == 1).await;

    wait_renewal(&pool, id).await;
    let other = add(&pool, KIND).await;
    wait_status(&pool, other, "done").await;
    assert!(!busy.ended.load(Ordering::SeqCst));

    busy.finish.store(true, Ordering::SeqCst);
    wait_status(&pool, id, "done").await;
    assert_eq!(state(&pool, id).await, ("done".into(), 1, None));
    assert_eq!(busy.runs.load(Ordering::SeqCst), 1);
    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn a_job_that_ignores_the_cancellation_does_not_prevent_stopping(pool: PgPool) {
    migrated(&pool).await;
    let busy = Busy::default();
    let id = add(&pool, HELD).await;
    let running = busy.start(
        &pool,
        Timing {
            grace: SHORT,
            cancel: SHORT,
            ..ONLY_NOTICES
        },
    );
    wait_for("the job", || busy.runs.load(Ordering::SeqCst) == 1).await;

    running.stop().await;

    assert!(!busy.ended.load(Ordering::SeqCst));
    assert_eq!(state(&pool, id).await, ("queued".into(), 0, None));
    busy.finish.store(true, Ordering::SeqCst);
}

#[sqlx::test(migrations = false)]
async fn a_database_that_does_not_answer_does_not_prevent_stopping(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let id = add(&pool, HELD).await;
    let running = start(
        &pool,
        &gate,
        Timing {
            review: SHORT,
            renew: SHORT,
            grace: SHORT,
            database: Duration::from_secs(1),
            ..ONLY_NOTICES
        },
    );
    wait_for("the job", || gate.active() == 1).await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE jobs IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .unwrap();

    tokio::time::timeout(LIMIT, running.stop())
        .await
        .expect("the workers did not stop");

    assert!(gate.dropped.load(Ordering::SeqCst));
    tx.rollback().await.unwrap();
    assert_ne!(state(&pool, id).await.0, "done");
}

#[sqlx::test(migrations = false)]
async fn the_queue_uses_at_most_three_connections_of_its_own(pool: PgPool) {
    migrated(&pool).await;
    let mut ids = Vec::new();
    for _ in 0..30 {
        ids.push(add(&pool, KIND).await);
    }
    let running = Workers::new(&pool)
        .timing(Timing {
            review: Duration::from_millis(5),
            renew: Duration::from_millis(5),
            ..ONLY_NOTICES
        })
        .handle(KIND, |task: Task| async move {
            for percent in 1..=20 {
                assert!(task.set_progress(percent).await.unwrap());
            }
            Ok(())
        })
        .start()
        .unwrap();

    let mut most = 0;
    for id in ids {
        while state(&pool, id).await.0 != "done" {
            most = most.max(connections(&pool).await);
        }
    }
    running.stop().await;

    assert!((2..=3).contains(&most), "{most}");
    let started = Instant::now();
    while connections(&pool).await > 0 {
        assert!(started.elapsed() < LIMIT, "the connections stayed open");
        sleep(Duration::from_millis(10)).await;
    }
}

#[sqlx::test(migrations = false)]
async fn the_queue_works_while_the_shared_connections_are_busy(pool: PgPool) {
    migrated(&pool).await;
    let shared = PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let busy = shared.begin().await.unwrap();
    let running = start(&shared, &Gate::new(), ONLY_NOTICES);

    let id = add(&pool, KIND).await;
    wait_status(&pool, id, "done").await;

    running.stop().await;
    busy.rollback().await.unwrap();
    shared.close().await;
}

#[sqlx::test(migrations = false)]
async fn a_job_of_an_unknown_kind_is_left_alone(pool: PgPool) {
    migrated(&pool).await;
    let unknown = add(&pool, "other.task").await;
    let known = add(&pool, KIND).await;
    let running = start(&pool, &Gate::new(), ONLY_NOTICES);

    wait_status(&pool, known, "done").await;
    running.stop().await;

    assert_eq!(state(&pool, unknown).await, ("queued".into(), 0, None));
}

#[sqlx::test(migrations = false)]
async fn errors_and_panics_are_saved_and_the_workers_continue(pool: PgPool) {
    migrated(&pool).await;
    let running = Workers::new(&pool)
        .timing(ONLY_NOTICES)
        .handle("test.error", |_| async { Err("test_error") })
        .handle("test.text", |_| async { Err("No existe ana@demo.edu") })
        .handle("test.panic", |_| async { panic!("ana@demo.edu") })
        .handle("test.early", |task: Task| {
            assert!(task.job.id < 0, "ana@demo.edu");
            async { Ok(()) }
        })
        .handle(KIND, |_| async { Ok(()) })
        .start()
        .unwrap();

    let error = add(&pool, "test.error").await;
    let text = add(&pool, "test.text").await;
    let panics = [
        add(&pool, "test.panic").await,
        add(&pool, "test.panic").await,
        add(&pool, "test.early").await,
    ];
    let last = add(&pool, KIND).await;

    wait_status(&pool, last, "done").await;
    wait_failure(&pool, error, "test_error").await;
    wait_failure(&pool, text, "invalid_error").await;
    for id in panics {
        wait_failure(&pool, id, jobs::PANIC).await;
    }
    let leaked: i64 =
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE jobs::text LIKE '%demo.edu%'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(leaked, 0);
    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn a_job_reports_its_progress(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let held = gate.clone();
    let running = Workers::new(&pool)
        .timing(ONLY_NOTICES)
        .handle(HELD, move |task: Task| {
            let gate = held.clone();
            async move {
                assert!(task.set_progress(40).await.unwrap());
                gate.pass().await
            }
        })
        .start()
        .unwrap();
    let id = add(&pool, HELD).await;

    wait_for("the job", || gate.active() == 1).await;
    let progress: i16 = sqlx::query_scalar("SELECT progress FROM jobs WHERE id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(progress, 40);

    gate.open.add_permits(1);
    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn the_review_finds_delayed_and_abandoned_jobs(pool: PgPool) {
    migrated(&pool).await;
    let old = now() - Duration::from_mins(10);
    let abandoned = jobs::enqueue(&pool, &NewJob::new(KIND), old)
        .await
        .unwrap()
        .unwrap();
    let running = start(
        &pool,
        &Gate::new(),
        Timing {
            review: Duration::from_millis(200),
            ..ONLY_NOTICES
        },
    );
    wait_status(&pool, abandoned, "done").await;

    let later = NewJob::new(KIND).run_at(now() + Duration::from_millis(600));
    let later = jobs::enqueue(&pool, &later, now()).await.unwrap().unwrap();
    sqlx::query(
        "UPDATE jobs SET status = 'running', finished_at = NULL, locked_at = $2, locked_by = $3 \
         WHERE id = $1",
    )
    .bind(abandoned)
    .bind(old)
    .bind(OTHER)
    .execute(&pool)
    .await
    .unwrap();

    wait_status(&pool, abandoned, "done").await;
    assert_eq!(
        state(&pool, abandoned).await,
        ("done".into(), 2, Some(jobs::WORKER_LOST.into()))
    );
    wait_status(&pool, later, "done").await;
    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn a_long_job_keeps_renewing_its_lock(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let id = add(&pool, HELD).await;
    let running = start(
        &pool,
        &gate,
        Timing {
            renew: SHORT,
            ..ONLY_NOTICES
        },
    );
    wait_for("the job", || gate.active() == 1).await;

    wait_renewal(&pool, id).await;
    assert_eq!(gate.active(), 1);

    gate.open.add_permits(1);
    wait_status(&pool, id, "done").await;
    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn a_lost_job_is_cancelled_and_left_to_its_new_worker(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let id = add(&pool, HELD).await;
    let running = start(
        &pool,
        &gate,
        Timing {
            renew: SHORT,
            ..ONLY_NOTICES
        },
    );
    wait_for("the job", || gate.active() == 1).await;

    sqlx::query("UPDATE jobs SET locked_by = $2 WHERE id = $1")
        .bind(id)
        .bind(OTHER)
        .execute(&pool)
        .await
        .unwrap();

    wait_for("the cancellation", || gate.dropped.load(Ordering::SeqCst)).await;
    running.stop().await;
    let owner: Option<Uuid> = sqlx::query_scalar("SELECT locked_by FROM jobs WHERE id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(owner, Some(OTHER));
    assert_eq!(state(&pool, id).await, ("running".into(), 1, None));
}

#[sqlx::test(migrations = false)]
async fn stopping_waits_for_the_running_jobs_and_takes_no_more(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let first = add(&pool, HELD).await;
    let second = add(&pool, HELD).await;
    let waiting = add(&pool, KIND).await;
    let running = start(&pool, &gate, ONLY_NOTICES);
    wait_for("two jobs running", || gate.active() == 2).await;

    let stopping = tokio::spawn(running.stop());
    sleep(Duration::from_millis(200)).await;
    assert!(!stopping.is_finished());
    gate.open.add_permits(2);
    stopping.await.unwrap();

    assert_eq!(state(&pool, first).await.0, "done");
    assert_eq!(state(&pool, second).await.0, "done");
    assert_eq!(state(&pool, waiting).await, ("queued".into(), 0, None));
}

#[sqlx::test(migrations = false)]
async fn a_job_that_outlasts_the_wait_returns_to_the_queue(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let id = add(&pool, HELD).await;
    let running = start(
        &pool,
        &gate,
        Timing {
            grace: SHORT,
            ..ONLY_NOTICES
        },
    );
    wait_for("the job", || gate.active() == 1).await;

    running.stop().await;

    assert!(gate.dropped.load(Ordering::SeqCst));
    assert_eq!(state(&pool, id).await, ("queued".into(), 0, None));
}

#[sqlx::test(migrations = false)]
async fn the_workers_reconnect_after_losing_the_database(pool: PgPool) {
    migrated(&pool).await;
    let running = start(&pool, &Gate::new(), ONLY_NOTICES);
    let before = add(&pool, KIND).await;
    wait_status(&pool, before, "done").await;
    let first = wait_listener(&pool, 0).await;

    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE datname = current_database() AND application_name = $1",
    )
    .bind(jobs::APPLICATION_NAME)
    .execute(&pool)
    .await
    .unwrap();
    wait_listener(&pool, first).await;

    for _ in 0..3 {
        let id = add(&pool, KIND).await;
        wait_status(&pool, id, "done").await;
    }
    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn the_workers_listen_again_after_a_long_outage(pool: PgPool) {
    migrated(&pool).await;
    let name: String = sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    let mut admin = PgConnection::connect(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    let running = start(&pool, &Gate::new(), ONLY_NOTICES);
    let first = wait_listener(&pool, 0).await;

    allow_connections(&mut admin, &name, false).await;
    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE datname = $1 AND application_name = $2",
    )
    .bind(&name)
    .bind(jobs::APPLICATION_NAME)
    .execute(&mut admin)
    .await
    .unwrap();
    sleep(Duration::from_millis(500)).await;
    allow_connections(&mut admin, &name, true).await;
    admin.close().await.unwrap();

    wait_listener(&pool, first).await;
    for _ in 0..3 {
        let id = add(&pool, KIND).await;
        wait_status(&pool, id, "done").await;
    }
    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn a_result_is_saved_when_the_database_returns(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let id = add(&pool, HELD).await;
    let running = start(&pool, &gate, ONLY_NOTICES);
    wait_for("the job", || gate.active() == 1).await;

    sqlx::query("ALTER TABLE jobs RENAME TO jobs_away")
        .execute(&pool)
        .await
        .unwrap();
    gate.open.add_permits(1);
    wait_for("the end", || gate.dropped.load(Ordering::SeqCst)).await;
    sleep(Duration::from_millis(200)).await;
    sqlx::query("ALTER TABLE jobs_away RENAME TO jobs")
        .execute(&pool)
        .await
        .unwrap();

    wait_status(&pool, id, "done").await;
    assert_eq!(state(&pool, id).await, ("done".into(), 1, None));
    running.stop().await;
}

#[sqlx::test(migrations = false)]
async fn dropping_the_handle_also_stops_the_workers(pool: PgPool) {
    migrated(&pool).await;
    let gate = Gate::new();
    let id = add(&pool, HELD).await;
    let running = start(
        &pool,
        &gate,
        Timing {
            grace: SHORT,
            ..ONLY_NOTICES
        },
    );
    wait_for("the job", || gate.active() == 1).await;

    drop(running);

    wait_status(&pool, id, "queued").await;
    let claimed: Option<Job> = jobs::claim(&pool, OTHER, &[HELD], now()).await.unwrap();
    assert_eq!(claimed.unwrap().id, id);
}
