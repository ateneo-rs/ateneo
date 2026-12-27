// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::net::IpAddr;
use std::path::Path;
use std::process::Output;

use ateneo_core::auth::admin;
use ateneo_core::auth::hashing::{self, Verification};
use ateneo_core::auth::keys::{EncryptionKey, LoginEmailKey};
use ateneo_core::auth::login::{self, LoginOutcome};
use ateneo_core::auth::password::Password;
use ateneo_core::auth::session::Client;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;

use crate::{
    ADMIN_PASSWORD, ateneo, ateneo_with, config_without_server, installed, secret_file, shown,
    site_installed, stderr, stdout, temp_path,
};

fn admin_create(config: &Path, email: &str, file: &Path) -> Output {
    ateneo_with(
        Some(config),
        &["admin", "create"],
        &[
            ("ATENEO_ADMIN_NAME", "Ana Pérez"),
            ("ATENEO_ADMIN_EMAIL", email),
            ("ATENEO_ADMIN_PASSWORD_FILE", file.to_str().unwrap()),
        ],
    )
}

async fn count_users(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(pool)
        .await
        .unwrap()
}

const NEW_PASSWORD: &str = "faroles verdes junto al rio";

fn admin_reset(config: &Path, args: &[&str], file: &Path) -> Output {
    let mut all = vec!["admin", "reset"];
    all.extend_from_slice(args);
    ateneo_with(
        Some(config),
        &all,
        &[("ATENEO_ADMIN_PASSWORD_FILE", file.to_str().unwrap())],
    )
}

async fn super_admin(pool: &PgPool, email: &str) -> Uuid {
    let new = admin::NewAdmin {
        display_name: "Ana Pérez",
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

async fn log_in(pool: &PgPool, key: &LoginEmailKey, email: &str, password: &str) -> LoginOutcome {
    let client = Client {
        ip: Some(IpAddr::from([10, 0, 0, 1])),
        user_agent: None,
    };
    login::login(
        pool,
        key,
        email,
        &Password::new(password),
        client,
        OffsetDateTime::now_utc(),
    )
    .await
    .unwrap()
}

async fn with_session_two_factor_and_failures(
    pool: &PgPool,
    key: &LoginEmailKey,
    user_id: Uuid,
    email: &str,
) {
    let outcome = log_in(pool, key, email, ADMIN_PASSWORD).await;
    assert!(matches!(outcome, LoginOutcome::Success(_)), "{outcome:?}");
    for _ in 0..2 {
        let outcome = log_in(pool, key, email, "una clave que no es la buena").await;
        assert!(matches!(outcome, LoginOutcome::Failure), "{outcome:?}");
    }
    sqlx::query(
        "INSERT INTO user_totp (user_id, secret_ciphertext, nonce, key_id, confirmed_at) \
         VALUES ($1, '\\x01', '\\x000000000000000000000000', 1, now())",
    )
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();
}

async fn user_count(pool: &PgPool, sql: &'static str, user_id: Uuid) -> i64 {
    sqlx::query_scalar(sql)
        .bind(user_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn failed_attempts(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM login_attempts WHERE NOT success")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn resets(pool: &PgPool) -> Vec<Value> {
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'admin.reset'")
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn has_password(pool: &PgPool, user_id: Uuid, password: &str) -> bool {
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await
        .unwrap();
    matches!(
        hashing::verify(password, Some(&hash)).await.unwrap(),
        Verification::Verified { .. }
    )
}

#[test]
fn admin_without_subcommand_lists_create_and_reset() {
    let help = stdout(&ateneo(None, &[]));
    assert!(help.contains("admin"), "{help}");

    let output = ateneo(None, &["admin"]);

    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("create"), "{text}");
    assert!(text.contains("reset"), "{text}");
    assert!(text.contains("super administrador"), "{text}");

    let reset = stdout(&ateneo(None, &["admin", "reset", "--help"]));
    assert!(
        reset.contains("ateneo admin reset [correo] [--yes]"),
        "{reset}"
    );
    assert!(reset.contains("--yes"), "{reset}");
}

#[test]
fn admin_commands_without_config_point_to_init() {
    let path = temp_path("admin-no-config");

    for command in ["create", "reset"] {
        let output = ateneo(Some(&path), &["admin", command]);

        assert!(!output.status.success(), "{command}");
        let text = stderr(&output);
        assert!(text.contains("Ejecuta primero `ateneo init`"), "{text}");
        assert!(!path.exists(), "{command}");
    }
}

#[test]
fn admin_commands_refuse_the_password_variable_without_showing_it() {
    let path = config_without_server("admin-password-variable");
    let secret = "valor-secreto-que-no-se-muestra";

    for command in ["create", "reset"] {
        let output = ateneo_with(
            Some(&path),
            &["admin", command],
            &[("ATENEO_ADMIN_PASSWORD", secret)],
        );

        assert!(!output.status.success(), "{command}");
        let text = shown(&output);
        assert!(text.contains("No se usa ATENEO_ADMIN_PASSWORD"), "{text}");
        assert!(!text.contains(secret), "{text}");
    }
    fs::remove_file(&path).unwrap();
}

#[test]
fn admin_create_lists_the_missing_variables() {
    let path = config_without_server("admin-missing");

    let none = ateneo(Some(&path), &["admin", "create"]);
    let some = ateneo_with(
        Some(&path),
        &["admin", "create"],
        &[("ATENEO_ADMIN_NAME", "Ana Pérez")],
    );

    assert!(!none.status.success());
    let text = stderr(&none);
    assert!(
        text.contains("Faltan: ATENEO_ADMIN_NAME, ATENEO_ADMIN_EMAIL, ATENEO_ADMIN_PASSWORD_FILE."),
        "{text}"
    );
    assert!(!some.status.success());
    let text = stderr(&some);
    assert!(
        text.contains("Faltan: ATENEO_ADMIN_EMAIL, ATENEO_ADMIN_PASSWORD_FILE."),
        "{text}"
    );
    fs::remove_file(&path).unwrap();
}

#[test]
fn admin_create_rejects_a_weak_password_before_connecting() {
    let path = config_without_server("admin-weak");
    for (name, password, reason) in [
        ("short", "corta", "Debe tener al menos 15 caracteres."),
        ("common", "123456789012345", "Es una contraseña muy común"),
        (
            "personal",
            "la clave de perez es larga",
            "No puede contener tu nombre ni tu correo.",
        ),
        (
            "site",
            "entrar a demo.edu.ec rapido",
            "No puede contener el nombre de Ateneo",
        ),
    ] {
        let secret = secret_file(&format!("admin-weak-{name}-password"), password.as_bytes());

        let output = admin_create(&path, "admin@demo.edu.ec", &secret);

        assert!(!output.status.success(), "{name}");
        let text = shown(&output);
        assert!(text.contains(reason), "{text}");
        assert!(!text.contains(password), "{text}");
        assert!(!text.contains("PostgreSQL"), "{text}");
        fs::remove_file(&secret).unwrap();
    }
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn admin_create_without_an_install_creates_nothing(pool: PgPool) {
    let path = installed(&pool, "admin-not-installed").await;
    let secret = secret_file("admin-not-installed-password", ADMIN_PASSWORD.as_bytes());

    let output = admin_create(&path, "admin@demo.edu.ec", &secret);

    assert!(!output.status.success());
    let text = shown(&output);
    assert!(text.contains("Primero ejecuta `ateneo init`"), "{text}");
    assert_eq!(count_users(&pool).await, 0);
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[sqlx::test(migrations = false)]
async fn admin_create_from_variables_counts_the_others_and_rejects_taken_emails(pool: PgPool) {
    let path = site_installed(&pool, "admin-create").await;
    let secret = secret_file(
        "admin-create-password",
        format!("{ADMIN_PASSWORD}\n").as_bytes(),
    );

    let first = admin_create(&path, "admin@demo.edu.ec", &secret);

    assert!(first.status.success(), "{}", stderr(&first));
    let text = shown(&first);
    assert!(
        text.contains("se creó la cuenta de super administrador admin@demo.edu.ec"),
        "{text}"
    );
    assert!(text.contains("en los próximos 7 días"), "{text}");
    assert!(!text.contains("Ya hay"), "{text}");
    assert!(!text.contains(ADMIN_PASSWORD), "{text}");
    assert_eq!(
        ateneo_core::settings::get_text(&pool, "site.state")
            .await
            .unwrap()
            .as_deref(),
        Some("fresh")
    );
    let audited: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'admin.create'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audited, 1);

    let second = admin_create(&path, "emergencia@demo.edu.ec", &secret);

    assert!(second.status.success(), "{}", stderr(&second));
    let text = shown(&second);
    assert!(
        text.contains("Ya hay 1 super administrador activo; esta será una cuenta de emergencia."),
        "{text}"
    );

    let taken = admin_create(&path, "ADMIN@demo.edu.ec", &secret);

    assert!(!taken.status.success());
    let text = shown(&taken);
    assert!(
        text.contains("Ya hay 2 super administradores activos"),
        "{text}"
    );
    assert!(
        text.contains("Para recuperarla usa `ateneo admin reset`"),
        "{text}"
    );
    assert!(!text.contains(ADMIN_PASSWORD), "{text}");
    assert_eq!(count_users(&pool).await, 2);
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[test]
fn admin_reset_without_a_terminal_needs_the_email_the_file_and_yes() {
    let path = config_without_server("admin-reset-missing");
    let secret = secret_file("admin-reset-missing-password", NEW_PASSWORD.as_bytes());

    let none = ateneo(Some(&path), &["admin", "reset"]);
    let without_yes = admin_reset(&path, &["admin@demo.edu.ec"], &secret);
    let without_file = ateneo_with(
        Some(&path),
        &["admin", "reset", "--yes"],
        &[("ATENEO_ADMIN_EMAIL", "admin@demo.edu.ec")],
    );

    assert!(!none.status.success());
    let text = stderr(&none);
    assert!(
        text.contains("Faltan: ATENEO_ADMIN_EMAIL, ATENEO_ADMIN_PASSWORD_FILE, --yes."),
        "{text}"
    );
    for (output, missing) in [
        (&without_yes, "Faltan: --yes."),
        (&without_file, "Faltan: ATENEO_ADMIN_PASSWORD_FILE."),
    ] {
        assert!(!output.status.success(), "{missing}");
        let text = shown(output);
        assert!(text.contains(missing), "{text}");
        assert!(!text.contains("PostgreSQL"), "{text}");
        assert!(!text.contains(NEW_PASSWORD), "{text}");
    }
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[test]
fn admin_reset_refuses_two_different_emails() {
    let path = config_without_server("admin-reset-conflict");
    let secret = secret_file("admin-reset-conflict-password", NEW_PASSWORD.as_bytes());

    let output = ateneo_with(
        Some(&path),
        &["admin", "reset", "admin@demo.edu.ec", "--yes"],
        &[
            ("ATENEO_ADMIN_EMAIL", "otra@demo.edu.ec"),
            ("ATENEO_ADMIN_PASSWORD_FILE", secret.to_str().unwrap()),
        ],
    );

    assert!(!output.status.success());
    let text = shown(&output);
    assert!(
        text.contains("El correo del argumento y el de ATENEO_ADMIN_EMAIL son distintos."),
        "{text}"
    );
    assert!(!text.contains("PostgreSQL"), "{text}");
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[test]
fn admin_reset_stops_on_an_invalid_key_without_showing_it() {
    let path = config_without_server("admin-reset-bad-key");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("\n[encryption]\nkey_id = 1\nkey = \"c2VjcmV0by1jb3J0bw==\"\n");
    fs::write(&path, &text).unwrap();
    let secret = secret_file("admin-reset-bad-key-password", NEW_PASSWORD.as_bytes());

    let output = admin_reset(&path, &["admin@demo.edu.ec", "--yes"], &secret);

    assert!(!output.status.success());
    let shown = shown(&output);
    assert!(shown.contains("encryption.key"), "{shown}");
    assert!(!shown.contains("c2VjcmV0"), "{shown}");
    assert!(!shown.contains("PostgreSQL"), "{shown}");
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[sqlx::test(migrations = false)]
async fn admin_reset_without_an_install_changes_nothing(pool: PgPool) {
    let path = installed(&pool, "admin-reset-not-installed").await;
    let secret = secret_file(
        "admin-reset-not-installed-password",
        NEW_PASSWORD.as_bytes(),
    );

    let output = admin_reset(&path, &["admin@demo.edu.ec", "--yes"], &secret);

    assert!(!output.status.success());
    let text = shown(&output);
    assert!(text.contains("Primero ejecuta `ateneo init`"), "{text}");
    assert!(resets(&pool).await.is_empty());
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[sqlx::test(migrations = false)]
async fn admin_reset_only_touches_active_super_admins(pool: PgPool) {
    let path = site_installed(&pool, "admin-reset-refused").await;
    let secret = secret_file("admin-reset-refused-password", NEW_PASSWORD.as_bytes());
    let demoted = super_admin(&pool, "otra@demo.edu.ec").await;
    sqlx::query("DELETE FROM role_assignments WHERE user_id = $1")
        .bind(demoted)
        .execute(&pool)
        .await
        .unwrap();
    let disabled = super_admin(&pool, "baja@demo.edu.ec").await;
    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(disabled)
        .execute(&pool)
        .await
        .unwrap();

    for (email, reason) in [
        (
            "otra@demo.edu.ec",
            "otra@demo.edu.ec no es super administrador",
        ),
        ("BAJA@demo.edu.ec", "está desactivada"),
        (
            "nadie@demo.edu.ec",
            "No hay ninguna cuenta con el correo nadie@demo.edu.ec",
        ),
    ] {
        let output = admin_reset(&path, &[email, "--yes"], &secret);

        assert!(!output.status.success(), "{email}");
        let text = shown(&output);
        assert!(text.contains(reason), "{text}");
        assert!(!text.contains("Listo"), "{text}");
    }
    assert!(has_password(&pool, demoted, ADMIN_PASSWORD).await);
    assert!(has_password(&pool, disabled, ADMIN_PASSWORD).await);
    assert!(resets(&pool).await.is_empty());
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[sqlx::test(migrations = false)]
async fn admin_reset_rejects_a_weak_password_and_changes_nothing(pool: PgPool) {
    let path = site_installed(&pool, "admin-reset-weak").await;
    let user_id = super_admin(&pool, "admin@demo.edu.ec").await;

    for (name, password, reason) in [
        ("short", "corta", "Debe tener al menos 15 caracteres."),
        (
            "personal",
            "la clave de perez es larga",
            "No puede contener tu nombre ni tu correo.",
        ),
    ] {
        let secret = secret_file(
            &format!("admin-reset-weak-{name}-password"),
            password.as_bytes(),
        );

        let output = admin_reset(&path, &["admin@demo.edu.ec", "--yes"], &secret);

        assert!(!output.status.success(), "{name}");
        let text = shown(&output);
        assert!(
            text.contains("ATENEO_ADMIN_PASSWORD_FILE no sirve"),
            "{text}"
        );
        assert!(text.contains(reason), "{text}");
        assert!(!text.contains(password), "{text}");
        fs::remove_file(&secret).unwrap();
    }
    assert!(has_password(&pool, user_id, ADMIN_PASSWORD).await);
    assert!(resets(&pool).await.is_empty());
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn admin_reset_with_the_key_clears_two_factor_sessions_and_failures(pool: PgPool) {
    let path = site_installed(&pool, "admin-reset-key").await;
    let key = ateneo_core::config::ensure_encryption_key(&path)
        .unwrap()
        .login_email_key();
    let before = fs::read(&path).unwrap();
    let user_id = super_admin(&pool, "admin@demo.edu.ec").await;
    with_session_two_factor_and_failures(&pool, &key, user_id, "admin@demo.edu.ec").await;
    assert_eq!(failed_attempts(&pool).await, 2);
    let secret = secret_file(
        "admin-reset-key-password",
        format!("{NEW_PASSWORD}\n").as_bytes(),
    );

    let output = ateneo_with(
        Some(&path),
        &["admin", "reset", "admin@demo.edu.ec", "--yes"],
        &[
            ("ATENEO_ADMIN_EMAIL", " ADMIN@demo.edu.ec "),
            ("ATENEO_ADMIN_PASSWORD_FILE", secret.to_str().unwrap()),
        ],
    );

    assert!(output.status.success(), "{}", shown(&output));
    let text = shown(&output);
    for expected in [
        "Se cambiará la contraseña de Ana Pérez (admin@demo.edu.ec).",
        "Se desactivará la verificación en dos pasos y sus códigos de respaldo.",
        "Se cerrará su sesión abierta.",
        "Listo: se restableció la cuenta admin@demo.edu.ec.",
        "en los próximos 7 días",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("intentos fallidos"), "{text}");
    assert!(!text.contains(NEW_PASSWORD), "{text}");
    assert!(has_password(&pool, user_id, NEW_PASSWORD).await);
    assert!(!has_password(&pool, user_id, ADMIN_PASSWORD).await);
    assert_eq!(
        user_count(
            &pool,
            "SELECT count(*) FROM user_totp WHERE user_id = $1",
            user_id
        )
        .await,
        0
    );
    assert_eq!(
        user_count(
            &pool,
            "SELECT count(*) FROM sessions WHERE user_id = $1 AND revoked_at IS NULL",
            user_id
        )
        .await,
        0
    );
    assert_eq!(failed_attempts(&pool).await, 0);
    assert_eq!(
        resets(&pool).await,
        [json!({"closed_sessions": 1, "two_factor_removed": true, "cleared_attempts": 2})]
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[sqlx::test(migrations = false)]
async fn admin_reset_without_a_key_keeps_the_failures_and_writes_no_key(pool: PgPool) {
    let path = site_installed(&pool, "admin-reset-no-key").await;
    let before = fs::read(&path).unwrap();
    let user_id = super_admin(&pool, "admin@demo.edu.ec").await;
    let elsewhere = EncryptionKey::new(1, [7u8; 32]).login_email_key();
    with_session_two_factor_and_failures(&pool, &elsewhere, user_id, "admin@demo.edu.ec").await;
    let secret = secret_file("admin-reset-no-key-password", NEW_PASSWORD.as_bytes());

    let output = admin_reset(&path, &["admin@demo.edu.ec", "--yes"], &secret);

    assert!(output.status.success(), "{}", shown(&output));
    let text = shown(&output);
    let before_confirming = text
        .find("no se borrarán los intentos fallidos de esta cuenta")
        .unwrap_or_else(|| panic!("falta el aviso previo: {text}"));
    let after = text
        .find("No se borraron los intentos fallidos")
        .unwrap_or_else(|| panic!("falta el aviso final: {text}"));
    assert!(before_confirming < after, "{text}");
    assert!(text.contains("Listo: se restableció la cuenta"), "{text}");
    assert!(has_password(&pool, user_id, NEW_PASSWORD).await);
    assert_eq!(failed_attempts(&pool).await, 2);
    assert_eq!(
        resets(&pool).await,
        [json!({"closed_sessions": 1, "two_factor_removed": true, "cleared_attempts": null})]
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(
        ateneo_core::config::encryption_key(&path)
            .unwrap()
            .is_none()
    );
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}
