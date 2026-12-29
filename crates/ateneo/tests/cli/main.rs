// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod admin;
mod config;
mod init;
mod status;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use ateneo_core::auth::admin::{NewAdmin, Outcome};
use ateneo_core::auth::password::Password;
use ateneo_core::module::Registry;
use serde_json::json;
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;

const ATENEO_VARS: &[&str] = &[
    "ATENEO_CONFIG",
    "ATENEO_DOMAIN",
    "ATENEO_PORT",
    "ATENEO_DATA_DIR",
    "ATENEO_DATABASE_URL",
    "ATENEO_DATABASE_URL_FILE",
    "ATENEO_DATABASE_MAX_CONNECTIONS",
    "ATENEO_ASCII",
    "ATENEO_SITE_LANGUAGE",
    "ATENEO_TIMEZONE",
    "ATENEO_ADMIN_NAME",
    "ATENEO_ADMIN_EMAIL",
    "ATENEO_ADMIN_PASSWORD",
    "ATENEO_ADMIN_PASSWORD_FILE",
    "MSYSTEM",
];

const ADMIN_PASSWORD: &str = "nubes moradas sobre quito";
const NO_SERVER_URL: &str = "postgres://nadie:clave@127.0.0.1:1/ninguna";

fn ateneo(config: Option<&Path>, args: &[&str]) -> Output {
    ateneo_with(config, args, &[])
}

fn ateneo_with(config: Option<&Path>, args: &[&str], vars: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ateneo"));
    for var in ATENEO_VARS {
        command.env_remove(var);
    }
    if let Some(config) = config {
        command.env("ATENEO_CONFIG", config);
    }
    command.envs(vars.iter().copied());
    command.args(args).stdin(Stdio::null()).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn temp_path(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "ateneo-cli-test-{}-{name}.toml",
        std::process::id()
    ));
    let _ = fs::remove_file(&path);
    path
}

async fn database_url(pool: &PgPool) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(pool)
        .await
        .unwrap();
    let cut = base.rfind('/').unwrap();
    format!("{}/{name}", &base[..cut])
}

fn secret_file(name: &str, bytes: &[u8]) -> PathBuf {
    let path = temp_path(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn shown(output: &Output) -> String {
    format!("{}{}", stdout(output), stderr(output))
}

async fn installed(pool: &PgPool, name: &str) -> PathBuf {
    ateneo_core::db::migrate(pool).await.unwrap();
    let path = temp_path(name);
    let text = ateneo_core::config::NewConfig {
        domain: "viejo.edu.ec".into(),
        database_url: Some(database_url(pool).await),
    }
    .to_toml();
    fs::write(&path, text).unwrap();
    path
}

async fn site_installed(pool: &PgPool, name: &str) -> PathBuf {
    let path = installed(pool, name).await;
    let answers = ateneo_core::install::Install {
        domain: "viejo.edu.ec".into(),
        database: ateneo_core::install::DatabaseSource::File,
        site_language: "es".into(),
        timezone: "UTC".into(),
        timezone_pending: false,
    };
    let now = OffsetDateTime::now_utc();
    ateneo_core::install::save(pool, &answers, None, &Registry::default(), now)
        .await
        .unwrap();
    path
}

async fn super_admin(pool: &PgPool, display_name: &str, email: &str) -> Uuid {
    let new = NewAdmin {
        display_name,
        email,
        password: &Password::new(ADMIN_PASSWORD),
    };
    let account = ateneo_core::auth::admin::prepare(&new, "viejo.edu.ec")
        .await
        .unwrap()
        .unwrap();
    match ateneo_core::auth::admin::create_super_admin(pool, &account, OffsetDateTime::now_utc())
        .await
        .unwrap()
    {
        Outcome::Created { user_id, .. } => user_id,
        other => panic!("expected a new account, got {other:?}"),
    }
}

fn config_without_server(name: &str) -> PathBuf {
    let path = temp_path(name);
    let text = ateneo_core::config::NewConfig {
        domain: "repositorio.demo.edu.ec".into(),
        database_url: Some(NO_SERVER_URL.into()),
    }
    .to_toml();
    fs::write(&path, text).unwrap();
    path
}

async fn installed_with_pending_utc(pool: &PgPool, name: &str) -> PathBuf {
    let path = installed(pool, name).await;
    ateneo_core::settings::set(pool, "site.state", &json!("install_incomplete"))
        .await
        .unwrap();
    ateneo_core::settings::set(pool, "site.timezone", &json!("UTC"))
        .await
        .unwrap();
    ateneo_core::settings::set(pool, "site.timezone_pending", &json!(true))
        .await
        .unwrap();
    path
}

#[test]
fn without_subcommand_shows_help() {
    let output = ateneo(None, &[]);

    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("Comandos:"));
    assert!(text.contains("init"));
    assert!(text.contains("config"));
    assert!(text.contains("status"));
    assert!(!text.contains("Usage"));
}

#[test]
fn help_mentions_verbose() {
    let output = ateneo(None, &["--help"]);

    assert!(stdout(&output).contains("--verbose"));
}

#[test]
fn help_mentions_plain_and_ascii() {
    let text = stdout(&ateneo(None, &["--help"]));

    assert!(text.contains("--plain"));
    assert!(text.contains("--ascii"));
    assert!(text.contains("ATENEO_ASCII=1"));
}

#[test]
fn plain_and_ascii_are_accepted_after_the_command() {
    let output = ateneo(None, &["config", "--plain", "--ascii"]);

    assert!(stderr(&output).contains("config set"));
    assert!(!stderr(&output).contains("--plain"));
}
