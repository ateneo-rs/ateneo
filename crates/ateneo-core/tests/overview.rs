// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use ateneo_core::config::DatabaseConfig;
use ateneo_core::db::{self, QueryProblem};
use ateneo_core::jobs::{self, Failures, LOCK_TIMEOUT, Recovered, Summary};
use ateneo_core::module::{
    Explanation, Health, HealthCheck, INVALID_CODE, Info, Known, Migration, Module, Modules,
    Overview, Registry, State, TIMEOUT,
};
use sqlx::types::time::OffsetDateTime;
use sqlx::{AssertSqlSafe, PgPool};
use tokio::time::{sleep, timeout};

const MINUTE: u64 = 60;
const NOW: u64 = 100 * MINUTE;
const LIMIT: Duration = Duration::from_secs(20);
const SHORT: Duration = Duration::from_millis(500);
const SECRET: &str = "ana@demo.edu";

type Check = for<'a> fn(&'a PgPool) -> HealthCheck<'a>;

#[derive(Clone, Copy)]
struct Sample {
    id: &'static str,
    depends_on: &'static [&'static str],
    migrations: &'static [Migration],
    check: Check,
}

impl Module for Sample {
    fn id(&self) -> &'static str {
        self.id
    }

    fn info(&self) -> Info {
        Info {
            name: "Prueba",
            explanation: Explanation {
                purpose: "Sirve para probar.",
                data: "No usa datos.",
                resources: "Casi ninguno.",
                credentials: "Ninguna.",
                on_disable: "No pasa nada.",
            },
            connections: &[],
            enabled_by_default: false,
        }
    }

    fn depends_on(&self) -> &'static [&'static str] {
        self.depends_on
    }

    fn migrations(&self) -> &'static [Migration] {
        self.migrations
    }

    fn health<'a>(&'a self, pool: &'a PgPool) -> HealthCheck<'a> {
        (self.check)(pool)
    }
}

fn good(_: &PgPool) -> HealthCheck<'_> {
    Box::pin(async { Health::Good })
}

fn sample(id: &'static str) -> Sample {
    Sample {
        id,
        depends_on: &[],
        migrations: &[],
        check: good,
    }
}

fn with_check(id: &'static str, check: Check) -> Sample {
    Sample {
        check,
        ..sample(id)
    }
}

fn registry(modules: &[Sample]) -> Registry {
    Registry::new(
        modules
            .iter()
            .map(|module| Arc::new(*module) as Arc<dyn Module>)
            .collect(),
    )
    .unwrap()
}

fn known(id: &'static str, state: State) -> Known {
    Known {
        id,
        name: "Prueba",
        state,
    }
}

fn at(seconds: u64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap() + Duration::from_secs(seconds)
}

async fn execute(pool: &PgPool, sql: &str) {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .execute(pool)
        .await
        .unwrap();
}

async fn turn_on(pool: &PgPool, ids: &[&str]) {
    sqlx::query(
        "INSERT INTO modules (module_id, enabled, changed_at) \
         SELECT id, true, now() FROM unnest($1::text[]) AS new (id)",
    )
    .bind(ids)
    .execute(pool)
    .await
    .unwrap();
}

async fn queued(pool: &PgPool, kind: &str, run_at: u64) {
    sqlx::query("INSERT INTO jobs (kind, run_at) VALUES ($1, $2)")
        .bind(kind)
        .bind(at(run_at))
        .execute(pool)
        .await
        .unwrap();
}

async fn running(pool: &PgPool, kind: &str, locked_at: OffsetDateTime) {
    sqlx::query(
        "INSERT INTO jobs (kind, status, run_at, attempts, locked_at, locked_by) \
         VALUES ($1, 'running', $2, 1, $3, gen_random_uuid())",
    )
    .bind(kind)
    .bind(at(0))
    .bind(locked_at)
    .execute(pool)
    .await
    .unwrap();
}

async fn ended(pool: &PgPool, kind: &str, status: &str, finished_at: u64) {
    sqlx::query("INSERT INTO jobs (kind, status, finished_at) VALUES ($1, $2, $3)")
        .bind(kind)
        .bind(status)
        .bind(at(finished_at))
        .execute(pool)
        .await
        .unwrap();
}

async fn everything_stored(pool: &PgPool) -> Vec<(String, String)> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT tablename::text FROM pg_tables WHERE schemaname = 'public' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut stored = Vec::new();
    for table in tables {
        let sql = format!(
            "SELECT coalesce(string_agg(concat(t.xmin, t.ctid, t), ',' ORDER BY t.ctid), '') \
             FROM {table} t"
        );
        let rows = sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_one(pool)
            .await
            .unwrap();
        stored.push((table, rows));
    }
    stored
}

#[sqlx::test(migrations = false)]
async fn an_empty_queue_has_nothing_to_report(pool: PgPool) {
    db::migrate(&pool).await.unwrap();

    let found = Registry::default().overview(&pool, at(NOW), LIMIT).await;

    let empty = Overview {
        queue: Ok(Summary::default()),
        modules: Ok(Modules::default()),
    };
    assert_eq!(found, empty);
}

#[sqlx::test(migrations = false)]
async fn every_job_is_counted_in_one_state(pool: PgPool) {
    db::migrate(&pool).await.unwrap();
    turn_on(&pool, &["uno", "antiguo"]).await;
    let registry = registry(&[sample("uno"), sample("dos")]);
    queued(&pool, "module.dos.read", 1).await;
    queued(&pool, "module.antiguo.read", 2).await;
    queued(&pool, "module.dos.read", NOW + MINUTE).await;
    queued(&pool, "module.uno.read", 30).await;
    queued(&pool, "text.extract", 20).await;
    queued(&pool, "text.extract", NOW).await;
    queued(&pool, "text.extract", NOW + 1).await;
    running(&pool, "text.extract", at(NOW - 30)).await;
    running(&pool, "text.extract", at(40)).await;
    running(&pool, "search.index", at(50)).await;
    ended(&pool, "text.extract", "done", 60).await;
    ended(&pool, "search.index", "failed", 70).await;
    ended(&pool, "text.extract", "failed", 90).await;
    ended(&pool, "search.index", "failed", 80).await;

    let found = registry.overview(&pool, at(NOW), LIMIT).await;

    let failures = |kind: &str, count, last| Failures {
        kind: kind.into(),
        count,
        last: at(last),
    };
    assert_eq!(
        found.queue,
        Ok(Summary {
            ready: 3,
            scheduled: 1,
            paused: 3,
            running: 1,
            stuck: 2,
            done: 1,
            failed: 3,
            ready_since: Some(at(20)),
            stuck_since: Some(at(40)),
            failures: vec![
                failures("text.extract", 1, 90),
                failures("search.index", 2, 80)
            ],
        })
    );
}

#[sqlx::test(migrations = false)]
async fn a_job_is_stuck_exactly_when_the_workers_would_recover_it(pool: PgPool) {
    db::migrate(&pool).await.unwrap();
    let now = at(NOW);
    running(&pool, "text.extract", now - LOCK_TIMEOUT).await;
    running(
        &pool,
        "text.extract",
        now - LOCK_TIMEOUT + Duration::from_millis(1),
    )
    .await;

    let found = jobs::summary(&pool, &[], now).await.unwrap();
    assert_eq!((found.stuck, found.running), (1, 1));

    let recovered = jobs::recover(&pool, now).await.unwrap();
    assert_eq!(
        recovered,
        Recovered {
            requeued: 1,
            failed: 0,
        }
    );
    let found = jobs::summary(&pool, &[], now).await.unwrap();
    assert_eq!((found.stuck, found.running, found.ready), (0, 1, 1));
}

#[sqlx::test(migrations = false)]
async fn the_payload_and_the_last_error_are_never_reported(pool: PgPool) {
    db::migrate(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO jobs (kind, status, finished_at, last_error, payload, unique_key) \
         VALUES ('text.extract', 'failed', now(), 'codigo_secreto', \
             jsonb_build_object('email', $1::text), $1)",
    )
    .bind(SECRET)
    .execute(&pool)
    .await
    .unwrap();

    let found = Registry::default().overview(&pool, at(NOW), LIMIT).await;

    assert_eq!(found.queue.as_ref().unwrap().failed, 1);
    let text = format!("{found:?}");
    assert!(!text.contains(SECRET), "{text}");
    assert!(!text.contains("codigo_secreto"), "{text}");
}

#[sqlx::test(migrations = false)]
async fn every_module_says_how_it_is(pool: PgPool) {
    db::migrate(&pool).await.unwrap();
    turn_on(&pool, &["uno", "espera", "antiguo"]).await;
    execute(
        &pool,
        "INSERT INTO modules (module_id, enabled, changed_at) \
         VALUES ('dos', false, now()), ('viejo', false, now())",
    )
    .await;
    let registry = registry(&[
        sample("uno"),
        sample("dos"),
        sample("nuevo"),
        Sample {
            depends_on: &["uno", "dos", "nuevo"],
            ..sample("espera")
        },
    ]);
    let before = everything_stored(&pool).await;

    let found = registry.overview(&pool, at(NOW), LIMIT).await;

    assert_eq!(everything_stored(&pool).await, before);

    assert_eq!(
        found.modules,
        Ok(Modules {
            known: vec![
                known("uno", State::On(Health::Good)),
                known("dos", State::Off),
                known("nuevo", State::Off),
                known("espera", State::Waiting(vec!["dos", "nuevo"])),
            ],
            unknown: vec!["antiguo".into(), "viejo".into()],
        })
    );
}

#[sqlx::test(migrations = false)]
async fn a_module_that_hangs_or_breaks_ends_with_a_fixed_code(pool: PgPool) {
    db::migrate(&pool).await.unwrap();
    turn_on(&pool, &["sano", "lento", "roto", "hablador"]).await;
    let registry = registry(&[
        sample("sano"),
        with_check("lento", |_| {
            Box::pin(async {
                sleep(2 * LIMIT).await;
                Health::Good
            })
        }),
        with_check("roto", |_| Box::pin(async { panic!("{SECRET}") })),
        with_check("hablador", |_| {
            Box::pin(async { Health::Warning("no entra ana@demo.edu") })
        }),
        with_check("apagado", |_| Box::pin(async { panic!("it was checked") })),
    ]);
    let started = Instant::now();

    let found = registry.overview(&pool, at(NOW), 2 * SHORT).await;

    assert!(started.elapsed() < LIMIT);
    assert!(!format!("{found:?}").contains(SECRET));
    assert_eq!(
        found.modules.unwrap().known,
        [
            known("sano", State::On(Health::Good)),
            known("lento", State::On(Health::Failing(TIMEOUT))),
            known("roto", State::On(Health::Failing(jobs::PANIC))),
            known("hablador", State::On(Health::Warning(INVALID_CODE))),
            known("apagado", State::Off),
        ]
    );
}

fn writes(pool: &PgPool) -> HealthCheck<'_> {
    Box::pin(async move {
        match sqlx::query("DELETE FROM jobs").execute(pool).await {
            Ok(_) => Health::Good,
            Err(_) => Health::Failing("write_rejected"),
        }
    })
}

#[sqlx::test(migrations = false)]
async fn the_report_writes_nothing(pool: PgPool) {
    db::migrate(&pool).await.unwrap();
    turn_on(&pool, &["uno"]).await;
    queued(&pool, "text.extract", 0).await;
    running(&pool, "text.extract", at(0)).await;
    ended(&pool, "text.extract", "done", 0).await;
    let registry = registry(&[
        Sample {
            migrations: &[Migration {
                version: 1,
                name: "sample",
                sql: "CREATE TABLE mod_uno_a ()",
            }],
            ..with_check("uno", writes)
        },
        sample("nuevo"),
    ]);
    let before = everything_stored(&pool).await;
    let base = std::env::var("DATABASE_URL").unwrap();
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let config = DatabaseConfig {
        url: format!("{}/{name}", base.rsplit_once('/').unwrap().0),
        max_connections: 3,
    };
    let read_only = db::connect_read_only(&config).await.unwrap();

    let found = registry.overview(&read_only, at(NOW), LIMIT).await;

    assert_eq!(
        found.modules.unwrap().known,
        [
            known("uno", State::On(Health::Failing("write_rejected"))),
            known("nuevo", State::Off),
        ]
    );
    assert_eq!(found.queue.unwrap().stuck, 1);
    for sql in [
        "INSERT INTO jobs (kind) VALUES ('text.extract')",
        "UPDATE modules SET enabled = false",
        "CREATE TABLE mod_uno_a ()",
    ] {
        assert!(sqlx::query(sql).execute(&read_only).await.is_err(), "{sql}");
    }
    let server_limit: String = sqlx::query_scalar("SHOW statement_timeout")
        .fetch_one(&read_only)
        .await
        .unwrap();
    assert_eq!(server_limit, "5s");
    read_only.close().await;
    assert_eq!(everything_stored(&pool).await, before);
}

#[sqlx::test(migrations = false)]
async fn an_old_install_reports_the_missing_tables(pool: PgPool) {
    let missing = Err(QueryProblem::MissingTable);
    let registry = registry(&[sample("uno")]);
    let found = registry.overview(&pool, at(NOW), LIMIT).await;
    assert_eq!(found.queue, missing);
    assert_eq!(found.modules, Err(QueryProblem::MissingTable));

    db::migrate(&pool).await.unwrap();
    queued(&pool, "text.extract", 0).await;
    queued(&pool, "module.uno.read", 0).await;
    execute(&pool, "DROP TABLE modules").await;
    let found = registry.overview(&pool, at(NOW), LIMIT).await;
    assert_eq!(found.modules, Err(QueryProblem::MissingTable));
    let queue = found.queue.unwrap();
    assert_eq!((queue.ready, queue.paused), (1, 1));
}

#[sqlx::test(migrations = false)]
async fn a_locked_table_does_not_hang_the_report(pool: PgPool) {
    db::migrate(&pool).await.unwrap();
    let registry = registry(&[sample("uno")]);

    let mut tx = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE jobs")
        .execute(&mut *tx)
        .await
        .unwrap();
    let found = timeout(LIMIT, registry.overview(&pool, at(NOW), SHORT))
        .await
        .expect("it hung");
    assert_eq!(found.queue, Err(QueryProblem::Timeout));
    assert_eq!(found.modules.unwrap().known, [known("uno", State::Off)]);

    sqlx::query("LOCK TABLE modules")
        .execute(&mut *tx)
        .await
        .unwrap();
    let found = timeout(LIMIT, registry.overview(&pool, at(NOW), SHORT))
        .await
        .expect("it hung");
    assert_eq!(found.queue, Err(QueryProblem::Timeout));
    assert_eq!(found.modules, Err(QueryProblem::Timeout));
    tx.rollback().await.unwrap();

    let mut connection = pool.acquire().await.unwrap();
    let cut_by_the_server = sqlx::raw_sql("SET statement_timeout = '50ms'; SELECT pg_sleep(20)")
        .execute(&mut *connection)
        .await
        .unwrap_err();
    assert_eq!(QueryProblem::of(&cut_by_the_server), QueryProblem::Timeout);
}

#[test]
fn query_problems_are_fixed_codes() {
    for (problem, code) in [
        (QueryProblem::MissingTable, "missing_table"),
        (QueryProblem::Timeout, "timeout"),
        (QueryProblem::DatabaseError, "database_error"),
    ] {
        assert_eq!(problem.as_str(), code);
    }
    let closed = sqlx::Error::PoolClosed;
    assert_eq!(QueryProblem::of(&closed), QueryProblem::DatabaseError);
}
