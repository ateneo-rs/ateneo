// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use ateneo_core::auth::permission::Permission;
use ateneo_core::auth::session::{self, Client};
use ateneo_core::install::{self, DatabaseSource, Install};
use ateneo_core::jobs::{self, NewJob};
use ateneo_core::module::{
    Arrival, Cause, Changed, Connection, Destination, Explanation, Health, HealthCheck, Info,
    Limits, Migration, Module, Refused, Registry, Stopped,
};
use serde_json::{Value, json};
use sqlx::postgres::PgListener;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use sqlx::{AssertSqlSafe, PgPool};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

const MINUTE: u64 = 60;
const DAY: u64 = 24 * 60 * MINUTE;
const LIMIT: Duration = Duration::from_secs(20);
const IP: &str = "192.0.2.7";

const OUTSIDE: &[Connection] = &[Connection {
    service: "Servicio de prueba",
    destination: Destination::Host("api.ejemplo.edu"),
}];

#[derive(Clone, Copy)]
struct Sample {
    id: &'static str,
    depends_on: &'static [&'static str],
    migrations: &'static [Migration],
    connections: &'static [Connection],
    enabled_by_default: bool,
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
            connections: self.connections,
            enabled_by_default: self.enabled_by_default,
        }
    }

    fn depends_on(&self) -> &'static [&'static str] {
        self.depends_on
    }

    fn migrations(&self) -> &'static [Migration] {
        self.migrations
    }

    fn health<'a>(&'a self, _: &'a PgPool) -> HealthCheck<'a> {
        Box::pin(async { Health::Good })
    }
}

fn sample(id: &'static str) -> Sample {
    Sample {
        id,
        depends_on: &[],
        migrations: &[],
        connections: &[],
        enabled_by_default: false,
    }
}

fn needs(id: &'static str, depends_on: &'static [&'static str]) -> Sample {
    Sample {
        depends_on,
        ..sample(id)
    }
}

fn with_sql(module: Sample, sql: &str) -> Sample {
    let migration = Migration {
        version: 1,
        name: "sample",
        sql: Box::leak(sql.to_string().into_boxed_str()),
    };
    Sample {
        migrations: Vec::leak(vec![migration]),
        ..module
    }
}

fn by_default(id: &'static str) -> Sample {
    Sample {
        enabled_by_default: true,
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

fn at(seconds: u64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap() + Duration::from_secs(seconds)
}

async fn migrated(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
}

async fn person(pool: &PgPool, permissions: &[Permission]) -> Uuid {
    let user: Uuid = sqlx::query_scalar(
        "INSERT INTO users (kind, display_name) VALUES ('staff', 'Ana Torres') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let role: Uuid = sqlx::query_scalar("INSERT INTO roles (name) VALUES ($1) RETURNING id")
        .bind(user.to_string())
        .fetch_one(pool)
        .await
        .unwrap();
    for permission in permissions {
        sqlx::query("INSERT INTO role_permissions (role_id, permission) VALUES ($1, $2)")
            .bind(role)
            .bind(permission.as_str())
            .execute(pool)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO role_assignments (user_id, role_id) VALUES ($1, $2)")
        .bind(user)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
    user
}

async fn open_session(pool: &PgPool, user: Uuid, now: OffsetDateTime) -> String {
    let mut tx = pool.begin().await.unwrap();
    let new = session::create(&mut tx, user, false, Client::default(), now)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    new.token.to_text().to_string()
}

async fn manager(pool: &PgPool) -> (Uuid, String) {
    let user = person(pool, &[Permission::ModulesManage]).await;
    (user, open_session(pool, user, at(0)).await)
}

async fn enable(
    registry: &Registry,
    pool: &PgPool,
    token: &str,
    id: &str,
) -> Result<Changed, Refused> {
    registry.enable(pool, token, id, false, None, at(0)).await
}

async fn disable(
    registry: &Registry,
    pool: &PgPool,
    token: &str,
    id: &str,
) -> Result<Changed, Refused> {
    registry.disable(pool, token, id, None, at(0)).await
}

async fn execute(pool: &PgPool, sql: &str) {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .execute(pool)
        .await
        .unwrap();
}

async fn count(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(AssertSqlSafe(sql.to_string()))
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn stored(pool: &PgPool) -> Vec<(String, bool)> {
    sqlx::query_as("SELECT module_id, enabled FROM modules ORDER BY module_id")
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn has_table(pool: &PgPool, name: &str) -> bool {
    sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

type Audited = (String, Option<Uuid>, Option<String>, Value, Option<String>);

async fn audited(pool: &PgPool) -> Vec<Audited> {
    sqlx::query_as(
        "SELECT action, actor_id, target_type || ':' || target_id, details, host(ip) \
         FROM audit_log WHERE action LIKE 'module.%' OR action = 'authz.denied' ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn save_install(pool: &PgPool, registry: &Registry) {
    let answers = Install {
        domain: "repositorio.demo.edu.ec".into(),
        database: DatabaseSource::Docker,
        site_language: "es".into(),
        timezone: "UTC".into(),
        timezone_pending: false,
    };
    install::save(pool, &answers, None, registry, at(0))
        .await
        .unwrap();
}

async fn wait_for_sleep(pool: &PgPool) {
    let sleeping = "SELECT count(*) FROM pg_stat_activity \
         WHERE datname = current_database() AND wait_event = 'PgSleep'";
    let started = Instant::now();
    while count(pool, sleeping).await == 0 {
        assert!(started.elapsed() < LIMIT, "the migration did not start");
        sleep(Duration::from_millis(5)).await;
    }
}

#[sqlx::test(migrations = false)]
async fn the_table_only_accepts_valid_rows(pool: PgPool) {
    migrated(&pool).await;
    let user = person(&pool, &[]).await;
    let insert = "INSERT INTO modules (module_id, enabled, changed_at, changed_by) VALUES";
    execute(&pool, &format!("{insert} ('uno', true, now(), '{user}')")).await;
    for row in [
        "('uno', false, now(), NULL)",
        "('mod_uno', false, now(), NULL)",
        "('Uno', false, now(), NULL)",
        "('', false, now(), NULL)",
        "('dos', NULL, now(), NULL)",
        "('dos', false, NULL, NULL)",
        "('dos', false, now(), gen_random_uuid())",
    ] {
        let sql = AssertSqlSafe(format!("{insert} {row}"));
        assert!(sqlx::raw_sql(sql).execute(&pool).await.is_err(), "{row}");
    }

    execute(&pool, "DELETE FROM users").await;
    let kept = "SELECT count(*) FROM modules WHERE enabled AND changed_by IS NULL";
    assert_eq!(count(&pool, kept).await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_new_install_starts_with_what_each_module_declares(pool: PgPool) {
    migrated(&pool).await;
    let registry = registry(&[by_default("stats"), sample("uno")]);

    save_install(&pool, &registry).await;

    assert_eq!(
        stored(&pool).await,
        [("stats".into(), true), ("uno".into(), false)]
    );
    assert_eq!(registry.enabled(&pool).await.unwrap(), ["stats"]);
    let by_ateneo = "SELECT count(*) FROM modules WHERE changed_by IS NULL";
    assert_eq!(count(&pool, by_ateneo).await, 2);

    let (_, token) = manager(&pool).await;
    disable(&registry, &pool, &token, "stats").await.unwrap();
    save_install(&pool, &registry).await;
    assert_eq!(registry.enabled(&pool).await.unwrap().len(), 0);
}

#[sqlx::test(migrations = false)]
async fn an_update_never_turns_a_module_on_or_off(pool: PgPool) {
    migrated(&pool).await;
    save_install(&pool, &registry(&[by_default("stats")])).await;
    let updated = registry(&[by_default("stats"), by_default("ocr")]);
    let expected = [("ocr".to_string(), false), ("stats".to_string(), true)];

    updated
        .store_new(&pool, Arrival::Update, at(DAY))
        .await
        .unwrap();
    assert_eq!(stored(&pool).await, expected);
    updated
        .store_new(&pool, Arrival::NewInstall, at(DAY))
        .await
        .unwrap();
    assert_eq!(stored(&pool).await, expected);
}

#[sqlx::test(migrations = false)]
async fn repeating_init_on_an_older_install_turns_nothing_on(pool: PgPool) {
    migrated(&pool).await;
    save_install(&pool, &Registry::default()).await;

    save_install(&pool, &registry(&[by_default("ocr")])).await;

    assert_eq!(stored(&pool).await, [("ocr".into(), false)]);
}

#[sqlx::test(migrations = false)]
async fn enabling_creates_the_tables_and_is_audited(pool: PgPool) {
    migrated(&pool).await;
    let registry = registry(&[with_sql(sample("uno"), "CREATE TABLE mod_uno_a ()")]);
    registry
        .store_new(&pool, Arrival::Update, at(0))
        .await
        .unwrap();
    let (user, token) = manager(&pool).await;
    let ip = Some(IP.parse().unwrap());

    let found = registry
        .enable(&pool, &token, "uno", true, ip, at(MINUTE))
        .await;
    assert_eq!(found, Ok(Changed::Done));
    assert!(has_table(&pool, "mod_uno_a").await);
    assert_eq!(registry.enabled(&pool).await.unwrap(), ["uno"]);
    let (changed_at, changed_by): (OffsetDateTime, Uuid) =
        sqlx::query_as("SELECT changed_at, changed_by FROM modules")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(changed_at >= at(MINUTE) && changed_at < at(2 * MINUTE));
    assert_eq!(changed_by, user);

    let again = enable(&registry, &pool, &token, "uno").await;
    assert_eq!(again, Ok(Changed::Unchanged));
    assert_eq!(
        audited(&pool).await,
        [(
            "module.enable".into(),
            Some(user),
            Some("module:uno".into()),
            json!({}),
            Some(IP.into())
        )]
    );
}

#[sqlx::test(migrations = false)]
async fn the_permission_is_checked_in_the_core(pool: PgPool) {
    migrated(&pool).await;
    let registry = registry(&[with_sql(sample("uno"), "CREATE TABLE mod_uno_a ()")]);
    let other = person(&pool, &[Permission::SettingsManage]).await;
    let token = open_session(&pool, other, at(0)).await;

    let found = enable(&registry, &pool, &token, "uno").await;
    assert_eq!(found, Err(Refused::MissingPermission));
    assert!(!has_table(&pool, "mod_uno_a").await);

    let (_, allowed) = manager(&pool).await;
    enable(&registry, &pool, &allowed, "uno").await.unwrap();
    let found = disable(&registry, &pool, &token, "uno").await;
    assert_eq!(found, Err(Refused::MissingPermission));
    assert_eq!(registry.enabled(&pool).await.unwrap(), ["uno"]);

    let unknown = enable(&registry, &pool, &token, "otro").await;
    assert_eq!(unknown, Err(Refused::MissingPermission));
    let denied: Vec<_> = audited(&pool)
        .await
        .into_iter()
        .filter(|entry| entry.0 == "authz.denied")
        .collect();
    let entry = |operation: &str| {
        (
            "authz.denied".to_string(),
            Some(other),
            None,
            json!({
                "operation": operation,
                "permission": "modules.manage",
                "reason": "missing_permission",
            }),
            None,
        )
    };
    assert_eq!(
        denied,
        [
            entry("module.enable"),
            entry("module.disable"),
            entry("module.enable")
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn two_step_verification_and_a_live_session_are_required(pool: PgPool) {
    migrated(&pool).await;
    let registry = registry(&[sample("uno"), sample("dos")]);
    let (user, token) = manager(&pool).await;
    enable(&registry, &pool, &token, "dos").await.unwrap();
    let since: OffsetDateTime =
        sqlx::query_scalar("SELECT mfa_required_since FROM users WHERE id = $1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(since, at(0));

    for (text, now) in [
        ("", at(0)),
        ("no-es-un-token", at(0)),
        (&token, at(16 * MINUTE)),
    ] {
        let on = registry.enable(&pool, text, "uno", false, None, now).await;
        assert_eq!(on, Err(Refused::InvalidSession), "{text}");
        let off = registry.disable(&pool, text, "dos", None, now).await;
        assert_eq!(off, Err(Refused::InvalidSession), "{text}");
    }

    let late = at(7 * DAY);
    let token = open_session(&pool, user, late).await;
    let on = registry
        .enable(&pool, &token, "uno", false, None, late)
        .await;
    assert_eq!(on, Err(Refused::TwoFactorRequired));
    let off = registry.disable(&pool, &token, "dos", None, late).await;
    assert_eq!(off, Err(Refused::TwoFactorRequired));
    assert_eq!(registry.enabled(&pool).await.unwrap(), ["dos"]);
    let reasons = "SELECT count(*) FROM audit_log \
         WHERE action = 'authz.denied' AND details->>'reason' = 'two_factor_required'";
    assert_eq!(count(&pool, reasons).await, 2);
}

#[sqlx::test(migrations = false)]
async fn every_missing_dependency_is_named(pool: PgPool) {
    migrated(&pool).await;
    let registry = registry(&[
        with_sql(needs("tres", &["dos"]), "CREATE TABLE mod_tres_a ()"),
        needs("dos", &["uno"]),
        sample("uno"),
        sample("otro"),
    ]);
    let (_, token) = manager(&pool).await;

    let found = enable(&registry, &pool, &token, "tres").await;
    assert_eq!(found, Err(Refused::MissingDependencies(vec!["uno", "dos"])));
    enable(&registry, &pool, &token, "uno").await.unwrap();
    let found = enable(&registry, &pool, &token, "tres").await;
    assert_eq!(found, Err(Refused::MissingDependencies(vec!["dos"])));
    assert!(!has_table(&pool, "mod_tres_a").await);
    assert_eq!(registry.enabled(&pool).await.unwrap(), ["uno"]);

    enable(&registry, &pool, &token, "dos").await.unwrap();
    let found = enable(&registry, &pool, &token, "tres").await;
    assert_eq!(found, Ok(Changed::Done));
}

#[sqlx::test(migrations = false)]
async fn a_module_that_connects_outside_needs_a_confirmation(pool: PgPool) {
    migrated(&pool).await;
    let outside = Sample {
        connections: OUTSIDE,
        ..with_sql(sample("uno"), "CREATE TABLE mod_uno_a ()")
    };
    let registry = registry(&[outside]);
    let (user, token) = manager(&pool).await;

    let found = enable(&registry, &pool, &token, "uno").await;
    assert_eq!(found, Err(Refused::ConfirmationRequired));
    assert!(!has_table(&pool, "mod_uno_a").await);
    assert!(audited(&pool).await.is_empty());

    let found = registry
        .enable(&pool, &token, "uno", true, None, at(0))
        .await;
    assert_eq!(found, Ok(Changed::Done));
    assert_eq!(
        audited(&pool).await,
        [(
            "module.enable".into(),
            Some(user),
            Some("module:uno".into()),
            json!({ "outside_confirmed": true }),
            None
        )]
    );
}

#[sqlx::test(migrations = false)]
async fn a_failed_migration_leaves_the_module_off(pool: PgPool) {
    migrated(&pool).await;
    let broken = "CREATE TABLE mod_uno_a (); SELECT 1 / 0";
    let registry = registry(&[with_sql(sample("uno"), broken)]);
    let (_, token) = manager(&pool).await;

    let found = enable(&registry, &pool, &token, "uno").await;

    let stopped = Stopped {
        module: Some("uno"),
        version: Some(1),
        cause: Cause::MigrationFailed,
    };
    assert_eq!(found, Err(Refused::Migration(stopped)));
    assert!(!has_table(&pool, "mod_uno_a").await);
    assert!(registry.enabled(&pool).await.unwrap().is_empty());
    assert!(audited(&pool).await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn disabling_keeps_the_data_and_names_who_needs_it(pool: PgPool) {
    migrated(&pool).await;
    let table = "CREATE TABLE mod_uno_a (id bigint); INSERT INTO mod_uno_a VALUES (7)";
    let registry = registry(&[
        with_sql(sample("uno"), table),
        needs("dos", &["uno"]),
        needs("tres", &["dos"]),
        needs("otro", &["uno"]),
    ]);
    let (user, token) = manager(&pool).await;
    for id in ["uno", "dos", "tres"] {
        enable(&registry, &pool, &token, id).await.unwrap();
    }

    let found = disable(&registry, &pool, &token, "uno").await;
    assert_eq!(found, Err(Refused::NeededBy(vec!["dos", "tres"])));
    assert_eq!(registry.enabled(&pool).await.unwrap().len(), 3);

    for id in ["tres", "dos", "uno"] {
        let found = disable(&registry, &pool, &token, id).await;
        assert_eq!(found, Ok(Changed::Done), "{id}");
    }
    let again = disable(&registry, &pool, &token, "uno").await;
    assert_eq!(again, Ok(Changed::Unchanged));
    assert!(registry.enabled(&pool).await.unwrap().is_empty());
    assert_eq!(count(&pool, "SELECT id FROM mod_uno_a").await, 7);
    let entries = audited(&pool).await;
    assert_eq!(entries.len(), 6);
    assert_eq!(
        entries[5],
        (
            "module.disable".into(),
            Some(user),
            Some("module:uno".into()),
            json!({}),
            None
        )
    );

    enable(&registry, &pool, &token, "uno").await.unwrap();
    assert_eq!(count(&pool, "SELECT id FROM mod_uno_a").await, 7);
}

#[sqlx::test(migrations = false)]
async fn the_jobs_of_a_disabled_module_wait(pool: PgPool) {
    migrated(&pool).await;
    let registry = registry(&[sample("uno"), sample("dos")]);
    let (_, token) = manager(&pool).await;
    let worker = Uuid::from_u128(1);
    let kinds = ["module.uno.read", "module.nadie.read", "text.extract"];
    let claim = || jobs::claim(&pool, worker, &kinds, at(MINUTE));
    for id in ["uno", "dos"] {
        enable(&registry, &pool, &token, id).await.unwrap();
    }
    for kind in [
        "module.uno.read",
        "module.uno.read",
        "module.nadie.read",
        "text.extract",
    ] {
        jobs::enqueue(&pool, &NewJob::new(kind), at(0))
            .await
            .unwrap()
            .unwrap();
    }

    let running = claim().await.unwrap().unwrap();
    assert_eq!(running.kind, "module.uno.read");
    disable(&registry, &pool, &token, "uno").await.unwrap();
    assert!(jobs::finish(&pool, &running, at(MINUTE)).await.unwrap());
    assert_eq!(claim().await.unwrap().unwrap().kind, "text.extract");
    assert_eq!(claim().await.unwrap(), None);
    let waiting = "SELECT count(*) FROM jobs WHERE status = 'queued' AND attempts = 0";
    assert_eq!(count(&pool, waiting).await, 2);

    let mut listener = PgListener::connect_with(&pool).await.unwrap();
    listener.listen(jobs::CHANNEL).await.unwrap();
    enable(&registry, &pool, &token, "uno").await.unwrap();
    timeout(LIMIT, listener.recv()).await.unwrap().unwrap();
    assert_eq!(claim().await.unwrap().unwrap().kind, "module.uno.read");
    assert_eq!(claim().await.unwrap(), None);
}

#[sqlx::test(migrations = false)]
async fn two_people_enabling_the_same_module_change_it_once(pool: PgPool) {
    migrated(&pool).await;
    let table = "CREATE TABLE mod_uno_a (); SELECT pg_sleep(0.2)";
    let registry = Arc::new(registry(&[with_sql(sample("uno"), table)]));
    let mut people = JoinSet::new();
    for _ in 0..4 {
        let (_, token) = manager(&pool).await;
        let (registry, pool) = (registry.clone(), pool.clone());
        people.spawn(async move { enable(&registry, &pool, &token, "uno").await.unwrap() });
    }

    let found = people.join_all().await;

    let done = found.iter().filter(|found| **found == Changed::Done);
    assert_eq!(done.count(), 1, "{found:?}");
    assert_eq!(audited(&pool).await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn changes_at_the_same_time_never_contradict_each_other(pool: PgPool) {
    migrated(&pool).await;
    let registry = Arc::new(registry(&[sample("uno"), needs("dos", &["uno"])]));
    let mut people = JoinSet::new();
    for person in 0..4 {
        let (_, token) = manager(&pool).await;
        let (registry, pool) = (registry.clone(), pool.clone());
        people.spawn(async move {
            for step in 0..12 {
                let id = if (person + step) % 3 == 0 {
                    "dos"
                } else {
                    "uno"
                };
                let found = if (person + step) % 2 == 0 {
                    enable(&registry, &pool, &token, id).await
                } else {
                    disable(&registry, &pool, &token, id).await
                };
                assert!(
                    matches!(
                        found,
                        Ok(_) | Err(Refused::MissingDependencies(_) | Refused::NeededBy(_))
                    ),
                    "{found:?}"
                );
            }
        });
    }
    people.join_all().await;

    let changes = audited(&pool).await;
    assert!(!changes.is_empty());
    let (mut uno, mut dos) = (false, false);
    for (action, _, target, _, _) in changes {
        let on = action == "module.enable";
        let state = if target.as_deref() == Some("module:uno") {
            &mut uno
        } else {
            &mut dos
        };
        assert_ne!(*state, on, "the same change was saved twice");
        *state = on;
        assert!(uno || !dos, "dos was on without uno");
    }
    let working = registry.enabled(&pool).await.unwrap();
    assert_eq!(working.contains(&"uno"), uno);
    assert_eq!(working.contains(&"dos"), dos);
}

#[sqlx::test(migrations = false)]
async fn everything_is_checked_again_after_the_migrations(pool: PgPool) {
    migrated(&pool).await;
    let slow = "CREATE TABLE mod_dos_a (); SELECT pg_sleep(4)";
    let registry = Arc::new(registry(&[
        sample("uno"),
        with_sql(needs("dos", &["uno"]), slow),
        with_sql(sample("tres"), "SELECT pg_sleep(4)"),
    ]));
    let (_, token) = manager(&pool).await;
    enable(&registry, &pool, &token, "uno").await.unwrap();

    let running = tokio::spawn({
        let (registry, pool, token) = (registry.clone(), pool.clone(), token.clone());
        async move { enable(&registry, &pool, &token, "dos").await }
    });
    wait_for_sleep(&pool).await;
    let found = timeout(
        Duration::from_secs(3),
        disable(&registry, &pool, &token, "uno"),
    )
    .await;
    assert_eq!(found.unwrap(), Ok(Changed::Done));
    assert_eq!(
        running.await.unwrap(),
        Err(Refused::MissingDependencies(vec!["uno"]))
    );
    assert!(registry.enabled(&pool).await.unwrap().is_empty());

    let running = tokio::spawn({
        let (registry, pool) = (registry.clone(), pool.clone());
        async move { enable(&registry, &pool, &token, "tres").await }
    });
    wait_for_sleep(&pool).await;
    execute(&pool, "DELETE FROM role_permissions").await;
    assert_eq!(running.await.unwrap(), Err(Refused::MissingPermission));
    assert!(registry.enabled(&pool).await.unwrap().is_empty());
}

#[sqlx::test(migrations = false)]
async fn unknown_and_missing_rows_count_as_off(pool: PgPool) {
    migrated(&pool).await;
    execute(
        &pool,
        "INSERT INTO modules (module_id, enabled, changed_at) VALUES ('antiguo', true, now())",
    )
    .await;
    let registry = registry(&[sample("uno")]);
    let (_, token) = manager(&pool).await;

    assert!(registry.enabled(&pool).await.unwrap().is_empty());
    for id in ["antiguo", "ana@demo.edu"] {
        let on = enable(&registry, &pool, &token, id).await;
        assert_eq!(on, Err(Refused::UnknownModule));
        let off = disable(&registry, &pool, &token, id).await;
        assert_eq!(off, Err(Refused::UnknownModule));
    }
    let off = disable(&registry, &pool, &token, "uno").await;
    assert_eq!(off, Ok(Changed::Unchanged));
    let on = enable(&registry, &pool, &token, "uno").await;
    assert_eq!(on, Ok(Changed::Done));
    registry
        .store_new(&pool, Arrival::Update, at(DAY))
        .await
        .unwrap();
    assert_eq!(
        stored(&pool).await,
        [("antiguo".into(), true), ("uno".into(), true)]
    );
}

#[sqlx::test(migrations = false)]
async fn a_module_waits_for_a_dependency_that_came_with_an_update(pool: PgPool) {
    migrated(&pool).await;
    let (_, token) = manager(&pool).await;
    let before = registry(&[sample("uno")]);
    enable(&before, &pool, &token, "uno").await.unwrap();
    let after = registry(&[
        with_sql(needs("uno", &["nuevo"]), "CREATE TABLE mod_uno_a ()"),
        with_sql(sample("nuevo"), "CREATE TABLE mod_nuevo_a ()"),
    ]);
    after
        .store_new(&pool, Arrival::Update, at(0))
        .await
        .unwrap();

    let working = after.enabled(&pool).await.unwrap();
    assert!(working.is_empty());
    let started = after.migrate(&working, &pool, Limits::default()).await;
    assert_eq!(started, Ok(Vec::new()));
    let found = enable(&after, &pool, &token, "uno").await;
    assert_eq!(found, Err(Refused::MissingDependencies(vec!["nuevo"])));

    let found = enable(&after, &pool, &token, "nuevo").await;
    assert_eq!(found, Ok(Changed::Done));
    assert_eq!(after.enabled(&pool).await.unwrap(), ["nuevo", "uno"]);
    assert!(has_table(&pool, "mod_uno_a").await);
}

#[sqlx::test(migrations = false)]
async fn a_waiting_module_is_migrated_by_the_last_dependency(pool: PgPool) {
    migrated(&pool).await;
    let (_, token) = manager(&pool).await;
    let before = registry(&[sample("uno")]);
    enable(&before, &pool, &token, "uno").await.unwrap();
    let after = Arc::new(registry(&[
        with_sql(needs("uno", &["dos", "tres"]), "CREATE TABLE mod_uno_a ()"),
        with_sql(sample("dos"), "SELECT pg_sleep(0.3)"),
        with_sql(sample("tres"), "SELECT pg_sleep(0.3)"),
    ]));

    let mut people = JoinSet::new();
    for id in ["dos", "tres"] {
        let (registry, pool, token) = (after.clone(), pool.clone(), token.clone());
        people.spawn(async move { enable(&registry, &pool, &token, id).await });
    }
    for found in people.join_all().await {
        assert_eq!(found, Ok(Changed::Done));
    }

    assert_eq!(after.enabled(&pool).await.unwrap().len(), 3);
    assert!(has_table(&pool, "mod_uno_a").await);
}

#[sqlx::test(migrations = false)]
async fn refusals_only_show_fixed_codes(pool: PgPool) {
    let stopped = Stopped {
        module: Some("uno"),
        version: Some(2),
        cause: Cause::Timeout,
    };
    for (refused, text) in [
        (Refused::InvalidSession, "invalid_session"),
        (Refused::MissingPermission, "missing_permission"),
        (Refused::TwoFactorRequired, "two_factor_required"),
        (Refused::UnknownModule, "unknown_module"),
        (
            Refused::MissingDependencies(vec!["uno", "dos"]),
            "missing_dependencies: uno dos",
        ),
        (Refused::NeededBy(vec!["dos"]), "needed_by: dos"),
        (Refused::ConfirmationRequired, "confirmation_required"),
        (Refused::Migration(stopped), "timeout: uno 2"),
        (Refused::Internal, "internal_error"),
    ] {
        assert_eq!(refused.to_string(), text);
    }

    let registry = registry(&[sample("uno")]);
    let token = "A".repeat(43);
    let found = enable(&registry, &pool, &token, "uno").await;
    assert_eq!(found, Err(Refused::Internal));
}
