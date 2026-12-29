// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use ateneo_core::auth::admin::{self, Account, NewAdmin};
use ateneo_core::auth::password::Password;
use ateneo_core::install::{self, DatabaseSource, Install, Saved};
use ateneo_core::module::Registry;
use ateneo_core::settings;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;

const DOMAIN: &str = "repositorio.demo.edu.ec";
const PASSWORD: &str = "nubes moradas sobre quito";

fn answers() -> Install {
    Install {
        domain: DOMAIN.into(),
        database: DatabaseSource::Docker,
        site_language: "es".into(),
        timezone: "America/Guayaquil".into(),
        timezone_pending: false,
    }
}

async fn save(pool: &PgPool, answers: &Install) -> sqlx::Result<Saved> {
    save_with(pool, answers, None).await
}

async fn save_with(
    pool: &PgPool,
    answers: &Install,
    admin: Option<&Account>,
) -> sqlx::Result<Saved> {
    let now = OffsetDateTime::now_utc();
    install::save(pool, answers, admin, &Registry::default(), now).await
}

async fn account(email: &str) -> Account {
    let new = NewAdmin {
        display_name: "Ana Pérez",
        email,
        password: &Password::new(PASSWORD),
    };
    admin::prepare(&new, DOMAIN).await.unwrap().unwrap()
}

async fn state(pool: &PgPool) -> Option<String> {
    settings::get_text(pool, settings::SITE_STATE)
        .await
        .unwrap()
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[sqlx::test(migrations = false)]
async fn save_stores_settings_and_audits(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();

    assert_eq!(save(&pool, &answers()).await.unwrap(), Saved::Installed);

    assert_eq!(
        settings::get_text(&pool, settings::SITE_LANGUAGE)
            .await
            .unwrap()
            .as_deref(),
        Some("es")
    );
    assert_eq!(
        settings::get_text(&pool, settings::SITE_TIMEZONE)
            .await
            .unwrap()
            .as_deref(),
        Some("America/Guayaquil")
    );
    assert_eq!(state(&pool).await.as_deref(), Some("install_incomplete"));

    let (actor, details): (String, Value) =
        sqlx::query_as("SELECT actor_kind, details FROM audit_log WHERE action = 'install.init'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(actor, "console");
    assert_eq!(
        details,
        json!({
            "domain": "repositorio.demo.edu.ec",
            "database": "docker",
            "site_language": "es",
            "timezone": "America/Guayaquil",
            "timezone_pending": false,
        })
    );
    assert!(!settings::timezone_pending(&pool).await.unwrap());
}

#[sqlx::test(migrations = false)]
async fn save_marks_a_utc_fallback_as_pending(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    let mut fallback = answers();
    fallback.timezone = "UTC".into();
    fallback.timezone_pending = true;

    save(&pool, &fallback).await.unwrap();

    assert!(settings::timezone_pending(&pool).await.unwrap());
    let pending: Value = sqlx::query_scalar(
        "SELECT details -> 'timezone_pending' FROM audit_log WHERE action = 'install.init'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending, json!(true));
}

#[sqlx::test(migrations = false)]
async fn repeating_the_install_with_a_chosen_zone_clears_the_mark(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    let mut fallback = answers();
    fallback.timezone_pending = true;
    save(&pool, &fallback).await.unwrap();

    save(&pool, &answers()).await.unwrap();

    assert!(!settings::timezone_pending(&pool).await.unwrap());
}

#[sqlx::test(migrations = false)]
async fn save_can_be_repeated_after_a_failed_install(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();

    save(&pool, &answers()).await.unwrap();
    let mut second = answers();
    second.timezone = "UTC".into();
    save(&pool, &second).await.unwrap();

    assert_eq!(
        settings::get_text(&pool, settings::SITE_TIMEZONE)
            .await
            .unwrap()
            .as_deref(),
        Some("UTC")
    );
}

#[sqlx::test(migrations = false)]
async fn save_fails_without_migrations_and_leaves_nothing(pool: PgPool) {
    assert!(save(&pool, &answers()).await.is_err());

    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_tables WHERE schemaname = 'public' AND tablename = 'settings'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(tables, 0);
}

#[sqlx::test(migrations = false)]
async fn save_with_an_account_creates_the_super_admin_and_leaves_fresh(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    let account = account("admin@demo.edu.ec").await;

    let saved = save_with(&pool, &answers(), Some(&account)).await.unwrap();

    let Saved::WithAdmin { user_id } = saved else {
        panic!("expected an account, got {saved:?}");
    };
    assert_eq!(state(&pool).await.as_deref(), Some("fresh"));
    let holder: Uuid = sqlx::query_scalar(
        "SELECT ra.user_id FROM role_assignments ra JOIN roles r ON r.id = ra.role_id \
         WHERE r.key = 'super_admin'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(holder, user_id);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM audit_log WHERE action IN ('install.init', 'admin.create')"
        )
        .await,
        2
    );
}

#[sqlx::test(migrations = false)]
async fn a_taken_email_rolls_back_the_whole_install(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    save(&pool, &answers()).await.unwrap();
    let first = account("admin@demo.edu.ec").await;
    admin::create_super_admin(&pool, &first, OffsetDateTime::now_utc())
        .await
        .unwrap();
    let before_users = count(&pool, "SELECT count(*) FROM users").await;
    let before_audit = count(&pool, "SELECT count(*) FROM audit_log").await;
    let mut other = answers();
    other.timezone = "UTC".into();
    let second = account("ADMIN@demo.edu.ec").await;

    let saved = save_with(&pool, &other, Some(&second)).await.unwrap();

    assert_eq!(saved, Saved::EmailTaken);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM users").await,
        before_users
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM audit_log").await,
        before_audit
    );
    assert_eq!(
        settings::get_text(&pool, settings::SITE_TIMEZONE)
            .await
            .unwrap()
            .as_deref(),
        Some("America/Guayaquil")
    );
    assert_eq!(state(&pool).await.as_deref(), Some("fresh"));
}
