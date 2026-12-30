// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ateneo_core::module::{
    Applied, Cause, Explanation, Health, HealthCheck, Info, Limits, Migration, Module, Registry,
    Stopped,
};
use sha2::{Digest, Sha256};
use sqlx::postgres::PgPoolOptions;
use sqlx::{AssertSqlSafe, PgPool};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep};

const LIMIT: Duration = Duration::from_secs(20);

const LIMITS: Limits = Limits {
    wait: LIMIT,
    lock: LIMIT,
    migration: LIMIT,
    answer: LIMIT,
};

struct Sample {
    id: &'static str,
    depends_on: &'static [&'static str],
    migrations: &'static [Migration],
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

    fn health<'a>(&'a self, _: &'a PgPool) -> HealthCheck<'a> {
        Box::pin(async { Health::Good })
    }
}

fn needs(id: &'static str, depends_on: &'static [&'static str], sql: &[&str]) -> Sample {
    let migrations: Vec<Migration> = (1..)
        .zip(sql)
        .map(|(version, sql)| Migration {
            version,
            name: "sample",
            sql: Box::leak((*sql).to_string().into_boxed_str()),
        })
        .collect();
    Sample {
        id,
        depends_on,
        migrations: Vec::leak(migrations),
    }
}

fn sample(id: &'static str, sql: &[&str]) -> Sample {
    needs(id, &[], sql)
}

fn registry(modules: Vec<Sample>) -> Registry {
    Registry::new(
        modules
            .into_iter()
            .map(|module| Arc::new(module) as Arc<dyn Module>)
            .collect(),
    )
    .unwrap()
}

async fn run(pool: &PgPool, modules: Vec<Sample>) -> Result<Vec<Applied>, Stopped> {
    run_with(pool, LIMITS, modules).await
}

async fn run_with(
    pool: &PgPool,
    limits: Limits,
    modules: Vec<Sample>,
) -> Result<Vec<Applied>, Stopped> {
    let enabled: Vec<_> = modules.iter().map(|module| module.id).collect();
    registry(modules).migrate(&enabled, pool, limits).await
}

fn applied(list: &[(&'static str, i64)]) -> Vec<Applied> {
    list.iter()
        .map(|&(module, version)| Applied { module, version })
        .collect()
}

fn stopped(module: &'static str, version: i64, cause: Cause) -> Stopped {
    Stopped {
        module: Some(module),
        version: Some(version),
        cause,
    }
}

async fn migrated(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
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

async fn tables(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT tablename::text FROM pg_tables WHERE tablename LIKE 'mod\\_%' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn recorded(pool: &PgPool) -> Vec<(String, i64)> {
    sqlx::query_as("SELECT module_id, version FROM module_migrations ORDER BY module_id, version")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[test]
fn the_limits_are_the_documented_ones() {
    assert_eq!(
        Limits::default(),
        Limits {
            wait: Duration::from_mins(1),
            lock: Duration::from_secs(10),
            migration: Duration::from_mins(5),
            answer: Duration::from_secs(10),
        }
    );
}

#[sqlx::test(migrations = false)]
async fn new_migrations_run_once_and_are_recorded(pool: PgPool) {
    migrated(&pool).await;
    let first = "CREATE TABLE mod_uno_a (id bigint)";
    let second = "ALTER TABLE mod_uno_a ADD COLUMN name text";

    let found = run(&pool, vec![sample("uno", &[first])]).await;
    assert_eq!(found, Ok(applied(&[("uno", 1)])));
    let found = run(&pool, vec![sample("uno", &[first, second])]).await;
    assert_eq!(found, Ok(applied(&[("uno", 2)])));
    let found = run(&pool, vec![sample("uno", &[first, second])]).await;
    assert_eq!(found, Ok(Vec::new()));

    let rows: Vec<(i64, String, Vec<u8>)> =
        sqlx::query_as("SELECT version, name, checksum FROM module_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .unwrap();
    let expected = [(1, first), (2, second)]
        .map(|(version, sql)| (version, "sample".into(), Sha256::digest(sql).to_vec()));
    assert_eq!(rows, expected);
    execute(&pool, "INSERT INTO mod_uno_a (id, name) VALUES (1, 'a')").await;
}

#[sqlx::test(migrations = false)]
async fn the_table_only_accepts_valid_rows(pool: PgPool) {
    migrated(&pool).await;
    let insert = "INSERT INTO module_migrations (module_id, version, name, checksum) VALUES";
    execute(&pool, &format!("{insert} ('uno', 1, 'first', sha256('a'))")).await;
    for row in [
        "('uno', 1, 'first', sha256('a'))",
        "('mod_uno', 1, 'first', sha256('a'))",
        "('uno', 0, 'first', sha256('a'))",
        "('uno', 2, 'Texto libre', sha256('a'))",
        "('uno', 2, 'first', 'a')",
    ] {
        let sql = AssertSqlSafe(format!("{insert} {row}"));
        assert!(sqlx::raw_sql(sql).execute(&pool).await.is_err(), "{row}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_failed_migration_leaves_nothing_behind(pool: PgPool) {
    migrated(&pool).await;
    let first = "CREATE TABLE mod_uno_a (id bigint)";
    let broken =
        "CREATE TABLE mod_uno_b (id bigint); INSERT INTO mod_uno_a VALUES (1); SELECT 1 / 0";
    let fixed = "CREATE TABLE mod_uno_b (id bigint)";

    let found = run(
        &pool,
        vec![
            sample("uno", &[first, broken, "CREATE TABLE mod_uno_c ()"]),
            sample("dos", &["CREATE TABLE mod_dos_a ()"]),
        ],
    )
    .await;
    assert_eq!(found, Err(stopped("uno", 2, Cause::MigrationFailed)));
    assert_eq!(tables(&pool).await, ["mod_uno_a"]);
    assert_eq!(recorded(&pool).await, [("uno".into(), 1)]);
    assert_eq!(count(&pool, "SELECT count(*) FROM mod_uno_a").await, 0);

    let found = run(&pool, vec![sample("uno", &[first, fixed])]).await;
    assert_eq!(found, Ok(applied(&[("uno", 2)])));
}

#[sqlx::test(migrations = false)]
async fn a_migration_cannot_close_its_transaction(pool: PgPool) {
    migrated(&pool).await;
    for close in [
        "COMMIT",
        "ROLLBACK",
        "COMMIT; BEGIN",
        "DO $$ BEGIN COMMIT; END $$",
    ] {
        let sql = format!("CREATE TABLE mod_uno_a (); {close}; CREATE TABLE mod_uno_b ()");
        let found = run(&pool, vec![sample("uno", &[&sql])]).await;
        assert_eq!(
            found,
            Err(stopped("uno", 1, Cause::MigrationFailed)),
            "{close}"
        );
        assert!(tables(&pool).await.is_empty(), "{close}");
        assert!(recorded(&pool).await.is_empty(), "{close}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_changed_migration_stops_everything_before_running(pool: PgPool) {
    migrated(&pool).await;
    let first = "CREATE TABLE mod_uno_a (id bigint)";
    run(&pool, vec![sample("uno", &[first])]).await.unwrap();

    let found = run(
        &pool,
        vec![
            sample("dos", &["CREATE TABLE mod_dos_a ()"]),
            sample(
                "uno",
                &[
                    "CREATE TABLE mod_uno_a (id integer)",
                    "CREATE TABLE mod_uno_b ()",
                ],
            ),
        ],
    )
    .await;
    assert_eq!(found, Err(stopped("uno", 1, Cause::ChangedMigration)));
    assert_eq!(tables(&pool).await, ["mod_uno_a"]);
    assert_eq!(recorded(&pool).await, [("uno".into(), 1)]);
}

#[sqlx::test(migrations = false)]
async fn windows_line_endings_do_not_change_the_checksum(pool: PgPool) {
    migrated(&pool).await;
    let unix = "CREATE TABLE mod_uno_a (\n    id bigint\n);\n";
    let windows = unix.replace('\n', "\r\n");
    let second = "CREATE FUNCTION mod_uno_f() RETURNS int LANGUAGE sql AS $$\r\nSELECT 1\r\n$$";

    run(&pool, vec![sample("uno", &[unix])]).await.unwrap();
    let found = run(&pool, vec![sample("uno", &[&windows, second])]).await;
    assert_eq!(found, Ok(applied(&[("uno", 2)])));
    let found = run(
        &pool,
        vec![sample("uno", &[unix, &second.replace("\r\n", "\n")])],
    )
    .await;
    assert_eq!(found, Ok(Vec::new()));
    let body: String = sqlx::query_scalar("SELECT prosrc FROM pg_proc WHERE proname = 'mod_uno_f'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(body, "\nSELECT 1\n");
}

#[sqlx::test(migrations = false)]
async fn an_older_program_stops_on_a_newer_database(pool: PgPool) {
    migrated(&pool).await;
    let (first, second) = ("CREATE TABLE mod_uno_a ()", "CREATE TABLE mod_uno_b ()");
    run(&pool, vec![sample("uno", &[first, second])])
        .await
        .unwrap();

    for older in [&[first] as &[&str], &[]] {
        let found = run(&pool, vec![sample("uno", older)]).await.unwrap_err();
        assert_eq!(found.cause, Cause::UnknownMigration);
        assert_eq!(found.module, Some("uno"));
    }
}

#[sqlx::test(migrations = false)]
async fn dependencies_are_migrated_first(pool: PgPool) {
    migrated(&pool).await;
    let modules = || {
        vec![
            needs(
                "alfa",
                &["beta"],
                &["CREATE TABLE mod_alfa_a AS SELECT * FROM mod_beta_b"],
            ),
            sample(
                "beta",
                &["CREATE TABLE mod_beta_a ()", "CREATE TABLE mod_beta_b ()"],
            ),
        ]
    };

    let found = registry(modules()).migrate(&["alfa"], &pool, LIMITS).await;
    assert_eq!(
        found,
        Err(Stopped {
            module: Some("alfa"),
            version: None,
            cause: Cause::DependencyDisabled,
        })
    );
    assert!(tables(&pool).await.is_empty());

    let found = run(&pool, modules()).await;
    assert_eq!(found, Ok(applied(&[("beta", 1), ("beta", 2), ("alfa", 1)])));
}

#[sqlx::test(migrations = false)]
async fn a_disabled_module_keeps_its_tables(pool: PgPool) {
    migrated(&pool).await;
    let registry = registry(vec![
        sample(
            "uno",
            &["CREATE TABLE mod_uno_a (id bigint); INSERT INTO mod_uno_a VALUES (7)"],
        ),
        sample("dos", &["CREATE TABLE mod_dos_a ()"]),
    ]);

    let found = registry.migrate(&["uno"], &pool, LIMITS).await;
    assert_eq!(found, Ok(applied(&[("uno", 1)])));
    let found = registry.migrate(&["dos"], &pool, LIMITS).await;
    assert_eq!(found, Ok(applied(&[("dos", 1)])));
    assert_eq!(registry.migrate(&[], &pool, LIMITS).await, Ok(Vec::new()));
    assert_eq!(count(&pool, "SELECT id FROM mod_uno_a").await, 7);

    let found = registry.migrate(&["uno", "dos"], &pool, LIMITS).await;
    assert_eq!(found, Ok(Vec::new()));
    assert_eq!(count(&pool, "SELECT id FROM mod_uno_a").await, 7);
}

#[sqlx::test(migrations = false)]
async fn several_processes_apply_each_migration_once(pool: PgPool) {
    migrated(&pool).await;
    let mut processes = JoinSet::new();
    for _ in 0..8 {
        let pool = pool.clone();
        processes.spawn(async move {
            run(
                &pool,
                vec![sample(
                    "uno",
                    &[
                        "CREATE TABLE mod_uno_a (id bigint); SELECT pg_sleep(0.2)",
                        "INSERT INTO mod_uno_a VALUES (1)",
                    ],
                )],
            )
            .await
            .unwrap()
        });
    }
    let mut found: Vec<_> = processes.join_all().await;
    found.sort_by_key(Vec::len);

    assert!(found[..7].iter().all(Vec::is_empty), "{found:?}");
    assert_eq!(found[7], applied(&[("uno", 1), ("uno", 2)]));
    assert_eq!(count(&pool, "SELECT count(*) FROM mod_uno_a").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_module_can_do_anything_with_its_own_objects(pool: PgPool) {
    migrated(&pool).await;
    execute(&pool, "INSERT INTO settings (key, value) VALUES ('a', '1')").await;
    let first = "CREATE TYPE mod_uno_kind AS ENUM ('a', 'b'); \
         CREATE DOMAIN mod_uno_text AS text CONSTRAINT short CHECK (char_length(value) < 9); \
         CREATE TYPE mod_uno_span AS RANGE (subtype = bigint); \
         CREATE SEQUENCE mod_uno_seq; \
         CREATE TABLE mod_uno_a ( \
             id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
             number bigint NOT NULL DEFAULT nextval('mod_uno_seq'), \
             kind mod_uno_kind, \
             name mod_uno_text, \
             long text UNIQUE, \
             CONSTRAINT positive CHECK (number > 0) \
         ); \
         CREATE TABLE mod_uno_b (a_id bigint REFERENCES mod_uno_a (id) ON DELETE CASCADE); \
         CREATE INDEX mod_uno_b_idx ON mod_uno_b (a_id); \
         CREATE STATISTICS mod_uno_stats ON number, kind FROM mod_uno_a; \
         CREATE VIEW mod_uno_view AS SELECT key FROM settings; \
         CREATE FUNCTION mod_uno_f() RETURNS trigger LANGUAGE plpgsql AS $f$ \
             BEGIN RETURN NEW; END $f$; \
         CREATE TRIGGER any_name BEFORE INSERT ON mod_uno_a \
             FOR EACH ROW EXECUTE FUNCTION mod_uno_f(); \
         INSERT INTO mod_uno_a (long) SELECT key FROM settings; \
         INSERT INTO mod_uno_b SELECT id FROM mod_uno_a;";
    let second = "ALTER TABLE mod_uno_a RENAME TO mod_uno_c; \
         ALTER TABLE mod_uno_c ADD COLUMN extra jsonb NOT NULL DEFAULT '{}'; \
         UPDATE mod_uno_c SET kind = 'b'; \
         TRUNCATE mod_uno_b; \
         DROP TABLE mod_uno_b; \
         DROP VIEW mod_uno_view; \
         DO $$ BEGIN \
             BEGIN SELECT 1 / 0; EXCEPTION WHEN OTHERS THEN DELETE FROM mod_uno_c; END; \
         END $$;";

    let found = run(&pool, vec![sample("uno", &[first, second])]).await;

    assert_eq!(found, Ok(applied(&[("uno", 1), ("uno", 2)])));
    assert_eq!(tables(&pool).await, ["mod_uno_c"]);
}

#[sqlx::test(migrations = false)]
async fn a_module_cannot_touch_anything_else(pool: PgPool) {
    migrated(&pool).await;
    execute(&pool, "INSERT INTO settings (key, value) VALUES ('a', '1')").await;
    let other = "CREATE TABLE mod_dos_a (id bigint PRIMARY KEY); INSERT INTO mod_dos_a VALUES (1)";
    run(&pool, vec![sample("dos", &[other])]).await.unwrap();
    let state = "SELECT md5(string_agg(c.oid || ' ' || c.xmin || ' ' || c.relname, ',' ORDER BY c.oid)) \
         FROM pg_class c WHERE relnamespace = 'public'::regnamespace";
    let before: String = sqlx::query_scalar(state).fetch_one(&pool).await.unwrap();

    for sql in [
        "CREATE TABLE otra (id bigint)",
        "CREATE TABLE mod_unox (id bigint)",
        "CREATE TEMP TABLE mod_uno_temp (id bigint)",
        "CREATE SCHEMA mod_uno_schema",
        "CREATE FUNCTION otra() RETURNS int LANGUAGE sql AS 'SELECT 1'",
        "CREATE TYPE otro AS ENUM ('a')",
        "CREATE DOMAIN otro AS text",
        "CREATE SEQUENCE otra",
        "CREATE VIEW otra AS SELECT 1",
        "CREATE COLLATION mod_uno_c (provider = libc, locale = 'C')",
        "CREATE TABLE mod_uno_a (id bigint); CREATE INDEX otro ON mod_uno_a (id)",
        "CREATE TABLE mod_uno_a (id bigint); ALTER TABLE mod_uno_a RENAME TO otra",
        "ALTER TABLE users ADD COLUMN extra text",
        "ALTER TABLE users ALTER COLUMN created_at SET DEFAULT now() - interval '1 day'",
        "ALTER TABLE users ALTER COLUMN display_name DROP NOT NULL",
        "ALTER TABLE users ADD CONSTRAINT mod_uno_c CHECK (display_name <> 'a')",
        "ALTER TABLE users RENAME TO mod_uno_users",
        "ALTER TABLE users ENABLE ROW LEVEL SECURITY",
        "ALTER SEQUENCE audit_log_id_seq INCREMENT BY 5",
        "CREATE INDEX mod_uno_i ON users (display_name)",
        "CREATE STATISTICS mod_uno_s ON kind, created_at FROM users",
        "CREATE RULE mod_uno_r AS ON DELETE TO settings DO INSTEAD NOTHING",
        "CREATE FUNCTION mod_uno_f() RETURNS trigger LANGUAGE plpgsql \
             AS $f$ BEGIN RETURN NULL; END $f$; \
         CREATE TRIGGER mod_uno_t BEFORE INSERT ON users \
             FOR EACH ROW EXECUTE FUNCTION mod_uno_f()",
        "CREATE TABLE mod_uno_a (user_id uuid REFERENCES users (id) ON DELETE CASCADE)",
        "CREATE TABLE mod_uno_a () INHERITS (settings)",
        "GRANT SELECT ON users TO PUBLIC",
        "CREATE POLICY mod_uno_p ON settings",
        "CREATE OPERATOR === (LEFTARG = text, RIGHTARG = text, FUNCTION = texteq)",
        "CREATE CAST (text AS bigint) WITH INOUT",
        "CREATE TEXT SEARCH CONFIGURATION mod_uno_c (COPY = pg_catalog.simple)",
        "CREATE TEXT SEARCH DICTIONARY mod_uno_d (TEMPLATE = pg_catalog.simple)",
        "CREATE PUBLICATION mod_uno_p",
        "CREATE FUNCTION mod_uno_f() RETURNS event_trigger LANGUAGE plpgsql \
             AS $f$ BEGIN END $f$; \
         CREATE EVENT TRIGGER mod_uno_e ON ddl_command_start EXECUTE FUNCTION mod_uno_f()",
        "ALTER DEFAULT PRIVILEGES GRANT SELECT ON TABLES TO PUBLIC",
        "REVOKE USAGE ON LANGUAGE plpgsql FROM PUBLIC",
        "DROP TABLE module_migrations",
        "DROP TABLE jobs",
        "TRUNCATE settings",
        "INSERT INTO settings (key, value) VALUES ('b', '1')",
        "UPDATE settings SET value = '2'",
        "DELETE FROM settings",
        "DO $$ BEGIN \
             BEGIN DELETE FROM settings; EXCEPTION WHEN OTHERS THEN NULL; END; \
         END $$",
        "CREATE FUNCTION mod_uno_f() RETURNS void LANGUAGE sql AS 'DELETE FROM settings'; \
         SELECT mod_uno_f()",
        "SET search_path = pg_catalog; DELETE FROM public.settings",
        "DROP TABLE mod_dos_a",
        "ALTER TABLE mod_dos_a ADD COLUMN extra text",
        "INSERT INTO mod_dos_a VALUES (2)",
        "CREATE TABLE mod_uno_a (dos_id bigint REFERENCES mod_dos_a (id))",
        "INSERT INTO module_migrations (module_id, version, name, checksum) \
             VALUES ('uno', 2, 'fake', sha256('a'))",
    ] {
        let found = run(&pool, vec![sample("uno", &[sql])]).await;
        assert_eq!(found, Err(stopped("uno", 1, Cause::ForeignChange)), "{sql}");
    }

    let after: String = sqlx::query_scalar(state).fetch_one(&pool).await.unwrap();
    assert_eq!(after, before);
    assert_eq!(recorded(&pool).await, [("dos".into(), 1)]);
    assert_eq!(count(&pool, "SELECT count(*) FROM settings").await, 1);
    assert_eq!(count(&pool, "SELECT count(*) FROM mod_dos_a").await, 1);
}

#[sqlx::test(migrations = false)]
async fn changes_from_another_program_are_not_blamed_on_the_module(pool: PgPool) {
    migrated(&pool).await;
    let running = tokio::spawn({
        let pool = pool.clone();
        async move {
            let sql = "CREATE TABLE mod_uno_a (); SELECT pg_sleep(1.5)";
            run(&pool, vec![sample("uno", &[sql])]).await
        }
    });
    wait_for_sleep(&pool).await;
    execute(
        &pool,
        "CREATE TABLE otra (id bigint); INSERT INTO settings (key, value) VALUES ('a', '1')",
    )
    .await;
    assert!(!running.is_finished());

    assert_eq!(running.await.unwrap(), Ok(applied(&[("uno", 1)])));
}

#[sqlx::test(migrations = false)]
async fn a_migration_does_not_change_the_next_one(pool: PgPool) {
    migrated(&pool).await;
    let found = run(
        &pool,
        vec![
            sample(
                "uno",
                &["CREATE TABLE mod_uno_a (); SET search_path = pg_catalog; \
                   SET default_transaction_read_only = on; SET statement_timeout = 1"],
            ),
            sample("dos", &["CREATE TABLE mod_dos_a (); SELECT pg_sleep(0.05)"]),
        ],
    )
    .await;
    assert_eq!(found, Ok(applied(&[("uno", 1), ("dos", 1)])));
    assert_eq!(tables(&pool).await, ["mod_dos_a", "mod_uno_a"]);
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
async fn a_slow_migration_is_stopped(pool: PgPool) {
    migrated(&pool).await;
    let limits = Limits {
        migration: Duration::from_millis(300),
        ..LIMITS
    };
    let slow = "CREATE TABLE mod_uno_a (); SET statement_timeout = 0; \
         SELECT pg_sleep(20); SELECT pg_sleep(20)";
    let started = Instant::now();

    let found = run_with(&pool, limits, vec![sample("uno", &[slow])]).await;

    assert_eq!(found, Err(stopped("uno", 1, Cause::Timeout)));
    assert!(started.elapsed() < LIMIT);
    assert!(tables(&pool).await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_table_locked_by_others_does_not_hang_a_migration(pool: PgPool) {
    migrated(&pool).await;
    let mut other = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE settings")
        .execute(&mut *other)
        .await
        .unwrap();
    let limits = Limits {
        lock: Duration::from_millis(300),
        ..LIMITS
    };
    let sql = "CREATE TABLE mod_uno_a AS SELECT * FROM settings";

    let found = run_with(&pool, limits, vec![sample("uno", &[sql])]).await;
    assert_eq!(found, Err(stopped("uno", 1, Cause::Busy)));

    other.rollback().await.unwrap();
    let found = run_with(&pool, limits, vec![sample("uno", &[sql])]).await;
    assert_eq!(found, Ok(applied(&[("uno", 1)])));
}

#[sqlx::test(migrations = false)]
async fn waiting_for_another_process_has_a_limit(pool: PgPool) {
    migrated(&pool).await;
    let running = tokio::spawn({
        let pool = pool.clone();
        async move {
            let sql = "CREATE TABLE mod_uno_a (); SELECT pg_sleep(2)";
            run(&pool, vec![sample("uno", &[sql])]).await
        }
    });
    wait_for_sleep(&pool).await;
    let limits = Limits {
        wait: Duration::from_millis(200),
        ..LIMITS
    };

    let found = run_with(&pool, limits, vec![sample("dos", &["SELECT 1"])]).await;

    assert_eq!(
        found,
        Err(Stopped {
            module: None,
            version: None,
            cause: Cause::Busy,
        })
    );
    assert_eq!(running.await.unwrap(), Ok(applied(&[("uno", 1)])));
}

async fn copy(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    frozen: Arc<AtomicBool>,
) {
    let mut buffer = vec![0; 8192];
    while let Ok(read) = from.read(&mut buffer).await {
        while frozen.load(Ordering::SeqCst) {
            sleep(Duration::from_millis(5)).await;
        }
        if read == 0 || to.write_all(&buffer[..read]).await.is_err() {
            break;
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_server_that_stops_answering_does_not_hang_the_program(pool: PgPool) {
    migrated(&pool).await;
    let options = (*pool.connect_options()).clone();
    let server = (options.get_host().to_string(), options.get_port());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let frozen = Arc::new(AtomicBool::new(false));
    let state = frozen.clone();
    let proxy = tokio::spawn(async move {
        let mut copies = JoinSet::new();
        while let Ok((client, _)) = listener.accept().await {
            let server = TcpStream::connect(server.clone()).await.unwrap();
            let (from_client, to_client) = client.into_split();
            let (from_server, to_server) = server.into_split();
            copies.spawn(copy(from_client, to_server, state.clone()));
            copies.spawn(copy(from_server, to_client, state.clone()));
        }
    });
    let through = PgPoolOptions::new().connect_lazy_with(options.host("127.0.0.1").port(port));
    let limits = Limits {
        migration: Duration::from_secs(3),
        answer: Duration::from_secs(1),
        ..LIMITS
    };
    let running = tokio::spawn(async move {
        let sql = "CREATE TABLE mod_uno_a (); SELECT pg_sleep(20)";
        run_with(&through, limits, vec![sample("uno", &[sql])]).await
    });
    wait_for_sleep(&pool).await;
    frozen.store(true, Ordering::SeqCst);

    let found = tokio::time::timeout(LIMIT, running).await;

    proxy.abort();
    assert_eq!(
        found.expect("it hung").unwrap(),
        Err(stopped("uno", 1, Cause::Timeout))
    );
    let busy = "SELECT count(*) FROM pg_stat_activity \
         WHERE datname = current_database() AND pid <> pg_backend_pid() AND state <> 'idle'";
    let started = Instant::now();
    while count(&pool, busy).await > 0 {
        assert!(started.elapsed() < LIMIT, "the connection is still open");
        sleep(Duration::from_millis(5)).await;
    }
}

#[sqlx::test(migrations = false)]
async fn errors_only_show_fixed_codes(pool: PgPool) {
    for (cause, code) in [
        (Cause::DependencyDisabled, "dependency_disabled"),
        (Cause::ChangedMigration, "changed_migration"),
        (Cause::UnknownMigration, "unknown_migration"),
        (Cause::MigrationFailed, "migration_failed"),
        (Cause::ForeignChange, "foreign_change"),
        (Cause::Timeout, "timeout"),
        (Cause::Busy, "busy"),
        (Cause::DatabaseError, "database_error"),
    ] {
        assert_eq!(cause.as_str(), code);
    }
    migrated(&pool).await;

    let sql = "DO $$ BEGIN RAISE EXCEPTION 'ana@demo.edu'; END $$";
    let found = run(&pool, vec![sample("uno", &[sql])]).await.unwrap_err();
    assert_eq!(found.to_string(), "migration_failed: uno 1");
    assert!(!format!("{found:?}").contains("demo.edu"));

    let closed = PgPoolOptions::new().connect_lazy_with(
        (*pool.connect_options())
            .clone()
            .password("clave-equivocada")
            .username("ana"),
    );
    let found = run(&closed, vec![sample("uno", &["SELECT 1"])])
        .await
        .unwrap_err();
    assert_eq!(found.to_string(), "database_error: ? 0");
    assert_eq!(format!("{found:?}").matches("ana").count(), 0);
}
