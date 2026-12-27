// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::Path;
use std::process::Command;

use ateneo_core::auth::admin;
use ateneo_core::auth::password::Password;
use serde_json::json;
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;

use crate::{
    ADMIN_PASSWORD, ateneo, installed, installed_with_pending_utc, site_installed, stderr, stdout,
    temp_path,
};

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
    assert!(
        text.contains("Super administradores activos: ninguno"),
        "{text}"
    );
    assert!(
        text.contains(
            "Aviso: no hay ningún super administrador activo. Ejecuta `ateneo admin create`."
        ),
        "{text}"
    );
    assert!(!text.contains(":ateneo@"));
    fs::remove_file(&path).unwrap();
}

async fn super_admin(pool: &PgPool, display_name: &str, email: &str) -> Uuid {
    let new = admin::NewAdmin {
        display_name,
        email,
        password: &Password::new(ADMIN_PASSWORD),
    };
    let account = admin::prepare(&new, "viejo.edu.ec").await.unwrap().unwrap();
    match admin::create_super_admin(pool, &account, OffsetDateTime::now_utc())
        .await
        .unwrap()
    {
        admin::Outcome::Created { user_id, .. } => user_id,
        other => panic!("expected a new account, got {other:?}"),
    }
}

async fn run_sql(pool: &PgPool, sql: &'static str, user_id: Uuid) {
    sqlx::query(sql).bind(user_id).execute(pool).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn status_lists_the_super_admins_and_two_step_verification(pool: PgPool) {
    let path = site_installed(&pool, "status-accounts").await;
    let ana = super_admin(&pool, "Ana Pérez", "ana@demo.edu.ec").await;
    run_sql(
        &pool,
        "INSERT INTO user_totp (user_id, secret_ciphertext, nonce, key_id, confirmed_at) \
         VALUES ($1, '\\x01', '\\x000000000000000000000000', 1, now())",
        ana,
    )
    .await;
    super_admin(&pool, "Luis Vega", "luis@demo.edu.ec").await;
    let carla = super_admin(&pool, "Carla Ruiz", "carla@demo.edu.ec").await;
    run_sql(
        &pool,
        "UPDATE role_assignments SET role_id = (SELECT id FROM roles WHERE key = 'admin') \
         WHERE user_id = $1",
        carla,
    )
    .await;
    run_sql(
        &pool,
        "UPDATE users SET mfa_required_since = now() - interval '8 days' WHERE id = $1",
        carla,
    )
    .await;

    let output = ateneo(Some(&path), &["status"]);

    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    let expected = [
        "Super administradores activos: 2",
        "Ana Pérez (ana@demo.edu.ec): verificación en dos pasos activa",
        "Luis Vega (luis@demo.edu.ec): en días de gracia, le quedan 7 días",
        "Otras cuentas que deben activar la verificación en dos pasos:",
        "Carla Ruiz (carla@demo.edu.ec): sin verificación en dos pasos y con los días de gracia vencidos",
        "Verificación en dos pasos obligatoria: 1 de 3 cuentas la tienen, 1 en días de gracia y 1 con los días de gracia vencidos",
        "Aviso: 1 cuenta pasó sus días de gracia sin activar la verificación en dos pasos: solo puede activarla o salir.",
    ];
    let positions: Vec<usize> = expected
        .iter()
        .map(|line| {
            text.find(line)
                .unwrap_or_else(|| panic!("falta «{line}»: {text}"))
        })
        .collect();
    assert!(positions.is_sorted(), "{text}");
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
