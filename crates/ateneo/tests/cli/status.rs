// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::json;
use sqlx::PgPool;

use crate::{ateneo, installed, installed_with_pending_utc, stderr, stdout, temp_path};

#[sqlx::test(migrations = false)]
async fn status_shows_connection_and_migrations(pool: PgPool) {
    let path = installed(&pool, "status").await;
    ateneo_core::settings::set(&pool, "site.state", &json!("install_incomplete"))
        .await
        .unwrap();

    let output = ateneo(Some(&path), &["status"]);

    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("Conexión: correcta"));
    assert!(text.contains("0001 settings audit log"));
    assert!(text.contains("Migraciones pendientes: ninguna"));
    assert!(text.contains("instalación incompleta"));
    assert!(!text.contains(":ateneo@"));
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn status_shows_a_pending_timezone(pool: PgPool) {
    let path = installed_with_pending_utc(&pool, "status-zone-pending").await;

    let output = ateneo(Some(&path), &["status"]);

    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("Zona horaria: UTC (pendiente"), "{text}");
    assert!(text.contains("ateneo config set site.timezone"));
    fs::remove_file(&path).unwrap();
}

#[test]
fn status_warns_when_other_users_can_read_the_config() {
    let path = temp_path("status-open");
    ateneo_core::config::create_new(
        &path,
        "domain = \"demo.edu\"\n[database]\nurl = \"postgres://nadie:clave@127.0.0.1:1/ninguna\"\n",
    )
    .unwrap();

    let private = stdout(&ateneo(Some(&path), &["status"]));
    assert!(!private.contains("pueden leer"), "{private}");

    open_to_other_users(&path);
    let text = stdout(&ateneo(Some(&path), &["status"]));
    let warning = text
        .lines()
        .find(|line| line.starts_with("Aviso: otros usuarios de este equipo pueden leer"))
        .unwrap_or_else(|| panic!("falta el aviso: {text}"));
    assert!(text.find(warning) < text.find("Conexión: falló"), "{text}");
    #[cfg(windows)]
    {
        assert!(warning.contains("/remove:g \"*S-1-5-32-545\""), "{warning}");
        assert!(!warning.contains("$env:"), "{warning}");
    }
    #[cfg(unix)]
    assert!(warning.contains("chmod 600"), "{warning}");

    let command = warning
        .split_once("ejecuta: ")
        .map(|(_, command)| command)
        .unwrap();
    run_in_shell(command);
    let fixed = stdout(&ateneo(Some(&path), &["status"]));
    assert!(!fixed.contains("pueden leer"), "{fixed}");
    fs::remove_file(&path).unwrap();
}

#[cfg(windows)]
fn run_in_shell(command: &str) {
    use std::os::windows::process::CommandExt;
    let output = Command::new("cmd")
        .raw_arg(format!("/C {command}"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
}

#[cfg(unix)]
fn run_in_shell(command: &str) {
    let output = Command::new("sh").args(["-c", command]).output().unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
}

#[cfg(windows)]
fn open_to_other_users(path: &Path) {
    let output = Command::new("icacls")
        .arg(path)
        .args(["/grant", "*S-1-5-32-545:R"])
        .output()
        .unwrap();
    assert!(output.status.success());
}

#[cfg(unix)]
fn open_to_other_users(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
}

const DOWN_PASSWORD: &str = "pw-status-down-7Qz3";

#[test]
fn status_reports_a_failed_connection() {
    let path = temp_path("status-down");
    fs::write(
        &path,
        format!(
            "domain = \"demo.edu\"\n[database]\nurl = \"postgres://nadie:{DOWN_PASSWORD}@127.0.0.1:1/ninguna\"\n"
        ),
    )
    .unwrap();

    let output = ateneo(Some(&path), &["status"]);

    assert!(!output.status.success());
    let text = stdout(&output);
    assert!(text.contains("Conexión: falló"));
    assert!(text.contains("No hay un servidor PostgreSQL en esa dirección."));
    assert!(!text.contains("Detalle técnico"));

    let verbose = ateneo(Some(&path), &["status", "--verbose"]);
    assert!(stdout(&verbose).contains("Detalle técnico"));

    let before = ateneo(Some(&path), &["--verbose", "status"]);
    assert!(stdout(&before).contains("Detalle técnico"));

    for run in [&output, &verbose, &before] {
        let shown = format!("{}{}", stdout(run), stderr(run));
        assert!(!shown.contains(DOWN_PASSWORD), "{shown}");
    }
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn status_explains_wrong_credentials(pool: PgPool) {
    let path = installed(&pool, "status-password").await;
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace(":ateneo@", ":incorrecta@")).unwrap();

    let output = ateneo(Some(&path), &["status"]);

    assert!(!output.status.success());
    let text = stdout(&output);
    assert!(text.contains("El usuario o la contraseña de PostgreSQL no son correctos."));
    assert!(!text.contains("28P01"));
    assert!(!text.contains("incorrecta"));
    fs::remove_file(&path).unwrap();
}
