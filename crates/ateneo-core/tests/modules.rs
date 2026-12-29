// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use ateneo_core::jobs::PANIC;
use ateneo_core::module::{
    self, Choice, Connection, Destination, Explanation, Health, HealthCheck, INVALID_CODE, Info,
    Migration, Module, ON_BY_DEFAULT, REDACTED, Reason, Registry, Rejected, Setting, SettingKind,
    TIMEOUT,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::Barrier;
use tokio::time::{Instant, sleep};

const WAIT: Duration = Duration::from_secs(2);
const LIMIT: Duration = Duration::from_secs(20);

const EXPLANATION: Explanation = Explanation {
    purpose: "Sirve para probar.",
    data: "No usa datos.",
    resources: "Casi ninguno.",
    credentials: "Ninguna.",
    on_disable: "No pasa nada.",
};

const INFO: Info = Info {
    name: "Prueba",
    explanation: EXPLANATION,
    connections: &[],
    enabled_by_default: false,
};

const ON: Info = Info {
    enabled_by_default: true,
    ..INFO
};

const OUTSIDE: &[Connection] = &[Connection {
    service: "Servicio de prueba",
    destination: Destination::Host("api.ejemplo.edu"),
}];

const TOKEN: Setting = Setting {
    key: "token",
    label: "Token",
    help: "Lo entrega el servicio.",
    kind: SettingKind::Secret,
};

const ADDRESS: Setting = Setting {
    key: "server_address",
    label: "Servidor",
    help: "Nombre del servidor.",
    kind: SettingKind::Text {
        default: "",
        max_chars: 253,
    },
};

type Check = Arc<dyn for<'a> Fn(&'a PgPool) -> HealthCheck<'a> + Send + Sync>;

struct Sample {
    id: &'static str,
    info: Info,
    depends_on: &'static [&'static str],
    settings: &'static [Setting],
    migrations: &'static [Migration],
    check: Check,
}

impl Module for Sample {
    fn id(&self) -> &'static str {
        self.id
    }

    fn info(&self) -> Info {
        self.info
    }

    fn depends_on(&self) -> &'static [&'static str] {
        self.depends_on
    }

    fn settings_schema(&self) -> &'static [Setting] {
        self.settings
    }

    fn migrations(&self) -> &'static [Migration] {
        self.migrations
    }

    fn health<'a>(&'a self, pool: &'a PgPool) -> HealthCheck<'a> {
        (self.check)(pool)
    }
}

fn sample(id: &'static str) -> Sample {
    Sample {
        id,
        info: INFO,
        depends_on: &[],
        settings: &[],
        migrations: &[],
        check: Arc::new(|_| Box::pin(async { Health::Good })),
    }
}

fn needs(id: &'static str, depends_on: &'static [&'static str]) -> Sample {
    Sample {
        depends_on,
        ..sample(id)
    }
}

fn with_info(id: &'static str, info: Info) -> Sample {
    Sample { info, ..sample(id) }
}

fn with_settings(settings: &'static [Setting]) -> Sample {
    Sample {
        settings,
        ..sample("prueba")
    }
}

fn with_check(id: &'static str, check: Check) -> Sample {
    Sample {
        check,
        ..sample(id)
    }
}

fn registry(modules: Vec<Sample>) -> Result<Registry, Rejected> {
    Registry::new(
        modules
            .into_iter()
            .map(|module| Arc::new(module) as Arc<dyn Module>)
            .collect(),
    )
}

fn rejection(modules: Vec<Sample>) -> (Option<&'static str>, Reason) {
    let rejected = registry(modules).err().expect("the registry accepted it");
    (rejected.module, rejected.reason)
}

fn ids(registry: &Registry) -> Vec<&'static str> {
    registry.modules().iter().map(|module| module.id).collect()
}

#[test]
fn a_registered_module_keeps_everything_it_declares() {
    const MIGRATIONS: &[Migration] = &[Migration {
        version: 1,
        name: "first",
        sql: "CREATE TABLE mod_prueba_uno (id bigint)",
    }];
    let registry = registry(vec![Sample {
        info: Info {
            connections: OUTSIDE,
            ..INFO
        },
        settings: &[TOKEN],
        migrations: MIGRATIONS,
        ..sample("prueba")
    }])
    .unwrap();

    let module = registry.get("prueba").unwrap();
    assert_eq!(module.info.explanation, EXPLANATION);
    assert!(module.info.connects_outside());
    assert_eq!(module.settings, [TOKEN]);
    assert_eq!(module.migrations, MIGRATIONS);
    assert!(registry.get("otro").is_none());
    assert!(!INFO.connects_outside());
}

#[test]
fn ids_have_only_lowercase_letters_and_up_to_twenty() {
    assert!(registry(vec![sample("a"), sample("abcdefghijklmnopqrst")]).is_ok());
    for id in [
        "",
        "abcdefghijklmnopqrstu",
        "Stats",
        "mod_ia",
        "ia-local",
        "ia2",
        "año",
        "ana@demo.edu",
    ] {
        assert_eq!(
            rejection(vec![sample(id)]),
            (None, Reason::InvalidId),
            "{id}"
        );
    }
}

#[test]
fn a_repeated_id_is_rejected() {
    assert_eq!(
        rejection(vec![sample("uno"), sample("dos"), sample("uno")]),
        (Some("uno"), Reason::DuplicateId)
    );
}

struct Changing(AtomicUsize);

impl Module for Changing {
    fn id(&self) -> &'static str {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            "primero"
        } else {
            "segundo"
        }
    }

    fn info(&self) -> Info {
        INFO
    }

    fn health<'a>(&'a self, _: &'a PgPool) -> HealthCheck<'a> {
        Box::pin(async { Health::Good })
    }
}

#[sqlx::test(migrations = false)]
async fn the_id_is_read_only_once(pool: PgPool) {
    let registry = Registry::new(vec![Arc::new(Changing(AtomicUsize::new(0)))]).unwrap();

    assert_eq!(ids(&registry), ["primero"]);
    assert!(registry.get("primero").is_some());
    assert!(registry.get("segundo").is_none());
    let reports = module::check(registry.modules(), &pool, LIMIT).await;
    assert_eq!(reports[0].module, "primero");
}

#[test]
fn a_missing_dependency_is_rejected() {
    assert_eq!(
        rejection(vec![sample("uno"), needs("dos", &["uno", "tres"])]),
        (Some("dos"), Reason::MissingDependency)
    );
}

#[test]
fn a_dependency_cycle_is_rejected() {
    assert_eq!(
        rejection(vec![needs("uno", &["uno"])]),
        (Some("uno"), Reason::DependencyCycle)
    );
    let (module, reason) = rejection(vec![
        sample("libre"),
        needs("fuera", &["libre", "uno"]),
        needs("uno", &["dos"]),
        needs("dos", &["tres"]),
        needs("tres", &["uno"]),
    ]);
    assert_eq!(reason, Reason::DependencyCycle);
    assert!(["uno", "dos", "tres"].contains(&module.unwrap()));
}

#[test]
fn modules_come_after_what_they_need() {
    let registry = registry(vec![
        needs("cuatro", &["dos", "tres"]),
        needs("tres", &["uno"]),
        needs("dos", &["uno"]),
        sample("uno"),
        sample("cinco"),
    ])
    .unwrap();
    assert_eq!(ids(&registry), ["uno", "tres", "dos", "cuatro", "cinco"]);
}

#[test]
fn only_statistics_and_ocr_can_come_enabled() {
    assert_eq!(ON_BY_DEFAULT, ["stats", "ocr"]);
    assert!(registry(vec![with_info("stats", ON), with_info("ocr", ON)]).is_ok());
    assert!(registry(vec![sample("stats"), sample("ocr")]).is_ok());
    for id in ["ai", "sword", "ranking", "library"] {
        assert_eq!(
            rejection(vec![with_info(id, ON)]),
            (Some(id), Reason::DefaultNotAllowed)
        );
    }
}

#[test]
fn a_module_that_connects_outside_cannot_come_enabled() {
    let connected = Info {
        connections: OUTSIDE,
        ..ON
    };
    assert_eq!(
        rejection(vec![with_info("stats", connected)]),
        (Some("stats"), Reason::DefaultConnectsOutside)
    );
}

#[test]
fn a_module_that_needs_a_disabled_one_cannot_come_enabled() {
    let stats = || Sample {
        depends_on: &["ocr"],
        ..with_info("stats", ON)
    };
    assert_eq!(
        rejection(vec![stats(), sample("ocr")]),
        (Some("stats"), Reason::DefaultNeedsDisabled)
    );
    assert!(registry(vec![stats(), with_info("ocr", ON)]).is_ok());
}

#[test]
fn every_part_of_the_explanation_is_required() {
    for (part, explanation) in [
        (
            "purpose",
            Explanation {
                purpose: " ",
                ..EXPLANATION
            },
        ),
        (
            "data",
            Explanation {
                data: "",
                ..EXPLANATION
            },
        ),
        (
            "resources",
            Explanation {
                resources: "",
                ..EXPLANATION
            },
        ),
        (
            "credentials",
            Explanation {
                credentials: "",
                ..EXPLANATION
            },
        ),
        (
            "on_disable",
            Explanation {
                on_disable: "\n",
                ..EXPLANATION
            },
        ),
    ] {
        let info = Info {
            explanation,
            ..INFO
        };
        assert_eq!(
            rejection(vec![with_info("prueba", info)]),
            (Some("prueba"), Reason::MissingText),
            "{part}"
        );
    }
    assert_eq!(
        rejection(vec![with_info("prueba", Info { name: "", ..INFO })]),
        (Some("prueba"), Reason::MissingText)
    );
}

#[test]
fn connections_say_where_they_go() {
    const TO_SETTING: &[Connection] = &[Connection {
        service: "Servicio de prueba",
        destination: Destination::Setting("server_address"),
    }];
    const TO_SECRET: &[Connection] = &[Connection {
        service: "Servicio de prueba",
        destination: Destination::Setting("token"),
    }];
    const NAMELESS: &[Connection] = &[Connection {
        service: "",
        destination: Destination::Host("api.ejemplo.edu"),
    }];
    const URL: &[Connection] = &[Connection {
        service: "Servicio de prueba",
        destination: Destination::Host("https://api.ejemplo.edu/v1"),
    }];
    const ANY: &[Connection] = &[Connection {
        service: "Servicio de prueba",
        destination: Destination::Host("*.ejemplo.edu"),
    }];
    let connected = |connections, settings| {
        vec![Sample {
            settings,
            ..with_info(
                "prueba",
                Info {
                    connections,
                    ..INFO
                },
            )
        }]
    };

    assert!(registry(connected(OUTSIDE, &[])).is_ok());
    assert!(registry(connected(TO_SETTING, &[ADDRESS])).is_ok());
    for (connections, settings) in [
        (TO_SETTING, &[] as &[Setting]),
        (TO_SECRET, &[TOKEN]),
        (NAMELESS, &[]),
        (URL, &[]),
        (ANY, &[]),
    ] {
        assert_eq!(
            rejection(connected(connections, settings)),
            (Some("prueba"), Reason::InvalidConnection),
            "{connections:?}"
        );
    }
}

#[test]
fn settings_must_be_complete_and_consistent() {
    const OPTIONS: &[Choice] = &[
        Choice {
            value: "local",
            label: "En este servidor",
        },
        Choice {
            value: "external",
            label: "Proveedor externo",
        },
    ];
    const VALID: &[Setting] = &[
        TOKEN,
        ADDRESS,
        Setting {
            key: "active",
            kind: SettingKind::Switch { default: false },
            ..ADDRESS
        },
        Setting {
            key: "daily_limit",
            kind: SettingKind::Number {
                default: 20,
                min: 1,
                max: 20,
            },
            ..ADDRESS
        },
        Setting {
            key: "engine",
            kind: SettingKind::Choice {
                default: "local",
                options: OPTIONS,
            },
            ..ADDRESS
        },
    ];
    const BAD_KEY: &[Setting] = &[Setting {
        key: "Clave secreta",
        ..TOKEN
    }];
    const NO_LABEL: &[Setting] = &[Setting { label: "", ..TOKEN }];
    const NO_HELP: &[Setting] = &[Setting { help: "", ..TOKEN }];
    const OUT_OF_RANGE: &[Setting] = &[Setting {
        kind: SettingKind::Number {
            default: 0,
            min: 1,
            max: 20,
        },
        ..ADDRESS
    }];
    const TOO_LONG: &[Setting] = &[Setting {
        kind: SettingKind::Text {
            default: "abc",
            max_chars: 2,
        },
        ..ADDRESS
    }];
    const NOT_AN_OPTION: &[Setting] = &[Setting {
        kind: SettingKind::Choice {
            default: "other",
            options: OPTIONS,
        },
        ..ADDRESS
    }];

    assert!(registry(vec![with_settings(VALID)]).is_ok());
    for settings in [
        &[TOKEN, TOKEN],
        BAD_KEY,
        NO_LABEL,
        NO_HELP,
        OUT_OF_RANGE,
        TOO_LONG,
        NOT_AN_OPTION,
    ] {
        assert_eq!(
            rejection(vec![with_settings(settings)]),
            (Some("prueba"), Reason::InvalidSettings),
            "{settings:?}"
        );
    }
}

#[test]
fn migrations_are_numbered_from_one_without_gaps() {
    const FIRST: Migration = Migration {
        version: 1,
        name: "first_table",
        sql: "SELECT 1",
    };
    const SECOND: Migration = Migration {
        version: 2,
        ..FIRST
    };
    const THIRD: Migration = Migration {
        version: 3,
        ..FIRST
    };
    let with = |migrations| {
        vec![Sample {
            migrations,
            ..sample("prueba")
        }]
    };

    assert!(registry(with(&[])).is_ok());
    assert!(registry(with(&[FIRST, SECOND, THIRD])).is_ok());
    for migrations in [
        &[FIRST, FIRST] as &[Migration],
        &[SECOND, FIRST],
        &[FIRST, THIRD],
        &[SECOND],
        &[Migration {
            version: 0,
            ..FIRST
        }],
        &[Migration {
            name: "Primera tabla",
            ..FIRST
        }],
        &[Migration {
            sql: " \n",
            ..FIRST
        }],
    ] {
        assert_eq!(
            rejection(with(migrations)),
            (Some("prueba"), Reason::InvalidMigrations),
            "{migrations:?}"
        );
    }
}

#[test]
fn secrets_are_never_visible() {
    let values = json!({
        "token": "clave-muy-secreta",
        "server_address": "ia.ejemplo.edu",
        "old_token": "clave-olvidada",
    });
    let shown = Value::from(module::visible(
        &[TOKEN, ADDRESS],
        values.as_object().unwrap(),
    ));

    assert_eq!(
        shown,
        json!({ "token": REDACTED, "server_address": "ia.ejemplo.edu" })
    );
    assert!(TOKEN.is_secret());
    assert!(!ADDRESS.is_secret());

    let empty = json!({ "token": null });
    assert!(module::visible(&[TOKEN], empty.as_object().unwrap()).is_empty());
}

#[test]
fn rejections_only_show_fixed_codes() {
    let codes = [
        (Reason::InvalidId, "invalid_id"),
        (Reason::DuplicateId, "duplicate_id"),
        (Reason::MissingText, "missing_text"),
        (Reason::InvalidSettings, "invalid_settings"),
        (Reason::InvalidConnection, "invalid_connection"),
        (Reason::InvalidMigrations, "invalid_migrations"),
        (Reason::MissingDependency, "missing_dependency"),
        (Reason::DependencyCycle, "dependency_cycle"),
        (Reason::DefaultNotAllowed, "default_not_allowed"),
        (Reason::DefaultConnectsOutside, "default_connects_outside"),
        (Reason::DefaultNeedsDisabled, "default_needs_disabled"),
    ];
    for (reason, code) in codes {
        assert_eq!(reason.as_str(), code);
    }

    let hidden = registry(vec![sample("ana@demo.edu")]).err().unwrap();
    assert_eq!(hidden.to_string(), "invalid_id: ?");
    assert!(!format!("{hidden:?}").contains("demo.edu"));
    let named = registry(vec![needs("uno", &["ana@demo.edu"])])
        .err()
        .unwrap();
    assert_eq!(named.to_string(), "missing_dependency: uno");
    assert!(!format!("{named:?}").contains("demo.edu"));
}

async fn health(pool: &PgPool, limit: Duration, modules: Vec<Sample>) -> Vec<Health> {
    let registry = registry(modules).unwrap();
    module::check(registry.modules(), pool, limit)
        .await
        .into_iter()
        .map(|report| report.health)
        .collect()
}

#[sqlx::test(migrations = false)]
async fn health_reports_what_each_module_answers(pool: PgPool) {
    assert_eq!(module::LIMIT, Duration::from_secs(5));
    let found = health(
        &pool,
        LIMIT,
        vec![
            with_check(
                "uno",
                Arc::new(|pool| {
                    Box::pin(async move {
                        match sqlx::query("SELECT 1").execute(pool).await {
                            Ok(_) => Health::Good,
                            Err(_) => Health::Failing("database_error"),
                        }
                    })
                }),
            ),
            with_check(
                "dos",
                Arc::new(|_| Box::pin(async { Health::Warning("low_space") })),
            ),
            with_check(
                "tres",
                Arc::new(|_| Box::pin(async { Health::Failing("no_model") })),
            ),
        ],
    )
    .await;
    assert_eq!(
        found,
        [
            Health::Good,
            Health::Warning("low_space"),
            Health::Failing("no_model")
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn a_free_text_answer_becomes_a_fixed_code(pool: PgPool) {
    let found = health(
        &pool,
        LIMIT,
        vec![
            with_check(
                "uno",
                Arc::new(|_| Box::pin(async { Health::Warning("Falla ana@demo.edu") })),
            ),
            with_check("dos", Arc::new(|_| Box::pin(async { Health::Failing("") }))),
        ],
    )
    .await;
    assert_eq!(
        found,
        [Health::Warning(INVALID_CODE), Health::Failing(INVALID_CODE)]
    );
}

#[sqlx::test(migrations = false)]
async fn a_panic_only_affects_its_module(pool: PgPool) {
    let found = health(
        &pool,
        LIMIT,
        vec![
            with_check("uno", Arc::new(|_| panic!("ana@demo.edu"))),
            with_check(
                "dos",
                Arc::new(|_| Box::pin(async { panic!("ana@demo.edu") })),
            ),
            sample("tres"),
        ],
    )
    .await;
    assert_eq!(
        found,
        [Health::Failing(PANIC), Health::Failing(PANIC), Health::Good]
    );
}

struct Dropped(Arc<AtomicBool>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn slow() -> Check {
    Arc::new(|_| {
        Box::pin(async {
            sleep(2 * LIMIT).await;
            Health::Good
        })
    })
}

#[sqlx::test(migrations = false)]
async fn a_slow_or_stuck_module_does_not_delay_the_others(pool: PgPool) {
    let finish = Arc::new(AtomicBool::new(false));
    let dropped = Arc::new(AtomicBool::new(false));
    let (stuck, waiting) = (finish.clone(), dropped.clone());
    let started = Instant::now();

    let found = health(
        &pool,
        WAIT,
        vec![
            with_check(
                "ocupado",
                Arc::new(move |_| {
                    let finish = stuck.clone();
                    Box::pin(async move {
                        let started = Instant::now();
                        while !finish.load(Ordering::SeqCst) && started.elapsed() < 2 * LIMIT {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Health::Good
                    })
                }),
            ),
            with_check(
                "lento",
                Arc::new(move |_| {
                    let guard = Dropped(waiting.clone());
                    Box::pin(async move {
                        sleep(2 * LIMIT).await;
                        drop(guard);
                        Health::Good
                    })
                }),
            ),
            with_check("lentob", slow()),
            with_check("lentoc", slow()),
            with_check("lentod", slow()),
            sample("sano"),
        ],
    )
    .await;

    let late = Health::Failing(TIMEOUT);
    assert_eq!(found, [late, late, late, late, late, Health::Good]);
    assert!(started.elapsed() < 3 * WAIT);
    while !dropped.load(Ordering::SeqCst) {
        assert!(
            started.elapsed() < LIMIT,
            "the slow check was not cancelled"
        );
        sleep(Duration::from_millis(10)).await;
    }
    finish.store(true, Ordering::SeqCst);
}

#[sqlx::test(migrations = false)]
async fn modules_are_checked_at_the_same_time(pool: PgPool) {
    let together = Arc::new(Barrier::new(3));
    let modules = ["uno", "dos", "tres"].map(|id| {
        let together = together.clone();
        with_check(
            id,
            Arc::new(move |_| {
                let together = together.clone();
                Box::pin(async move {
                    together.wait().await;
                    Health::Good
                })
            }),
        )
    });
    assert_eq!(
        health(&pool, LIMIT, modules.into()).await,
        [Health::Good; 3]
    );
}

#[sqlx::test(migrations = false)]
async fn only_the_chosen_modules_are_checked(pool: PgPool) {
    let registry = registry(vec![sample("uno"), sample("dos"), sample("tres")]).unwrap();
    let chosen = registry
        .modules()
        .iter()
        .filter(|module| module.id != "dos");
    let checked: Vec<_> = module::check(chosen, &pool, LIMIT)
        .await
        .into_iter()
        .map(|report| report.module)
        .collect();
    assert_eq!(checked, ["uno", "tres"]);
}
