// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;

use serde_json::{Value, json};
use sqlx::PgPool;

use crate::{ateneo, database_url, installed, installed_with_pending_utc, stderr, stdout};

#[cfg(windows)]
#[test]
fn config_in_git_bash_also_points_to_set() {
    let output = crate::ateneo_with(None, &["config"], &[("MSYSTEM", "MINGW64")]);

    let text = stderr(&output);
    assert!(text.contains("winpty ateneo config"), "{text}");
    assert!(text.contains("config set"));
}

#[test]
fn config_menu_without_terminal_points_to_set() {
    let output = ateneo(None, &["config"]);

    assert!(!output.status.success());
    assert!(stderr(&output).contains("config set"));
}

#[test]
fn config_set_rejects_unknown_options() {
    let output = ateneo(None, &["config", "set", "color", "rojo", "--yes"]);

    assert!(!output.status.success());
    assert!(stderr(&output).contains("site.timezone"));
}

#[test]
fn config_set_without_terminal_needs_yes() {
    let output = ateneo(None, &["config", "set", "port", "9000"]);

    assert!(!output.status.success());
    assert!(stderr(&output).contains("--yes"));
}

#[sqlx::test(migrations = false)]
async fn config_set_changes_the_file_and_audits(pool: PgPool) {
    let path = installed(&pool, "set-domain").await;

    let output = ateneo(
        Some(&path),
        &["config", "set", "domain", "nuevo.edu.ec", "--yes"],
    );

    assert!(output.status.success(), "{}", stderr(&output));
    let shown = stdout(&output);
    assert!(shown.contains("Antes: viejo.edu.ec"));
    assert!(shown.contains("Después: nuevo.edu.ec"));
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains("domain = \"nuevo.edu.ec\"")
    );

    let (actor, target, details): (String, Option<String>, Value) = sqlx::query_as(
        "SELECT actor_kind, target_id, details FROM audit_log WHERE action = 'config.set'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(actor, "console");
    assert_eq!(target.as_deref(), Some("domain"));
    assert_eq!(
        details,
        json!({"key": "domain", "old": "viejo.edu.ec", "new": "nuevo.edu.ec"})
    );
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn config_set_hides_the_database_password(pool: PgPool) {
    let path = installed(&pool, "set-url").await;
    let url = database_url(&pool)
        .await
        .replacen("postgres://", "postgresql://", 1);

    let output = ateneo(
        Some(&path),
        &["config", "set", "database.url", &url, "--yes"],
    );

    assert!(output.status.success(), "{}", stderr(&output));
    let shown = stdout(&output);
    assert!(shown.contains("Antes: postgres://ateneo:***@"));
    assert!(shown.contains("Después: postgresql://ateneo:***@"));
    assert!(!shown.contains(":ateneo@"));
    assert!(fs::read_to_string(&path).unwrap().contains(&url));

    let details: Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'config.set'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(details.to_string().contains("***"));
    assert!(!details.to_string().contains(":ateneo@"));
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn config_set_with_same_value_changes_nothing(pool: PgPool) {
    let path = installed(&pool, "set-same").await;

    let output = ateneo(
        Some(&path),
        &["config", "set", "domain", "viejo.edu.ec", "--yes"],
    );

    assert!(output.status.success());
    assert!(stdout(&output).contains("No se cambió nada"));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn config_set_changes_settings_and_audits(pool: PgPool) {
    let path = installed(&pool, "set-timezone").await;

    let output = ateneo(
        Some(&path),
        &[
            "config",
            "set",
            "site.timezone",
            "America/Guayaquil",
            "--yes",
        ],
    );

    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        ateneo_core::settings::get_text(&pool, "site.timezone")
            .await
            .unwrap()
            .as_deref(),
        Some("America/Guayaquil")
    );
    let target: String =
        sqlx::query_scalar("SELECT target_type FROM audit_log WHERE action = 'config.set'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(target, "setting");

    let output = ateneo(
        Some(&path),
        &["config", "set", "site.timezone", "Marte/Olympus", "--yes"],
    );
    assert!(!output.status.success());
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn config_set_rejects_invalid_values_without_writing(pool: PgPool) {
    let path = installed(&pool, "set-invalid").await;
    let before = fs::read_to_string(&path).unwrap();

    let output = ateneo(Some(&path), &["config", "set", "port", "0", "--yes"]);

    assert!(!output.status.success());
    assert!(stderr(&output).contains("65535"));
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn setting_the_timezone_clears_the_pending_mark(pool: PgPool) {
    let path = installed_with_pending_utc(&pool, "set-zone-pending").await;

    let output = ateneo(
        Some(&path),
        &[
            "config",
            "set",
            "site.timezone",
            "America/Guayaquil",
            "--yes",
        ],
    );

    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        !ateneo_core::settings::timezone_pending(&pool)
            .await
            .unwrap()
    );
    let text = stdout(&ateneo(Some(&path), &["status"]));
    assert!(text.contains("Zona horaria: America/Guayaquil"), "{text}");
    assert!(!text.contains("(pendiente"));
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn confirming_utc_also_clears_the_pending_mark(pool: PgPool) {
    let path = installed_with_pending_utc(&pool, "set-zone-utc").await;

    let output = ateneo(
        Some(&path),
        &["config", "set", "site.timezone", "UTC", "--yes"],
    );

    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!stdout(&output).contains("No se cambió nada"));
    assert!(
        !ateneo_core::settings::timezone_pending(&pool)
            .await
            .unwrap()
    );
    let audits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'config.set'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audits, 1);
    fs::remove_file(&path).unwrap();
}
