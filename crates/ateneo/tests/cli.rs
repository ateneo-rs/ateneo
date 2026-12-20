// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use ateneo_core::auth::admin;
use ateneo_core::auth::hashing::{self, Verification};
use serde_json::{Value, json};
use sqlx::PgPool;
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

fn init_with_admin_file(path: &Path, url: &str, file: &Path) -> Output {
    ateneo_with(
        Some(path),
        &["init"],
        &[
            ("ATENEO_DOMAIN", "repositorio.demo.edu.ec"),
            ("ATENEO_DATABASE_URL", url),
            ("ATENEO_TIMEZONE", "America/Guayaquil"),
            ("ATENEO_ADMIN_NAME", "Ana Pérez"),
            ("ATENEO_ADMIN_EMAIL", "admin@demo.edu.ec"),
            ("ATENEO_ADMIN_PASSWORD_FILE", file.to_str().unwrap()),
        ],
    )
}

fn assert_hides_password(output: &Output, url: &str) {
    let userinfo = url.split_once("://").unwrap().1.split_once('@').unwrap().0;
    let password = userinfo.split_once(':').unwrap().1;
    assert!(!password.is_empty());
    let shown = format!("{}{}", stdout(output), stderr(output));
    assert!(!shown.contains(&format!(":{password}@")), "{shown}");
    assert!(!shown.contains(url), "{shown}");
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
    ateneo_core::install::save(pool, &answers, None, OffsetDateTime::now_utc())
        .await
        .unwrap();
    path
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
fn init_does_not_overwrite_an_existing_file() {
    let path = temp_path("init-exists");
    fs::write(&path, "domain = \"mio.edu\"\n").unwrap();

    let output = ateneo(Some(&path), &["init"]);

    assert!(!output.status.success());
    assert!(stderr(&output).contains("Ya existe"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "domain = \"mio.edu\"\n");
    fs::remove_file(&path).unwrap();
}

#[test]
fn init_without_terminal_explains_what_to_do() {
    let path = temp_path("init-no-tty");

    let output = ateneo(Some(&path), &["init"]);

    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("docker compose exec -it"));
    assert!(
        text.contains("Faltan: ATENEO_DOMAIN, ATENEO_DATABASE_URL o ATENEO_DATABASE_URL_FILE.")
    );
    assert!(text.contains("ATENEO_TIMEZONE"));
    assert!(!path.exists());
}

#[test]
fn automatic_init_lists_only_what_is_missing() {
    let path = temp_path("init-auto-missing");

    let output = ateneo_with(Some(&path), &["init"], &[("ATENEO_DOMAIN", "demo.edu.ec")]);

    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(
        text.contains("Faltan: ATENEO_DATABASE_URL o ATENEO_DATABASE_URL_FILE."),
        "{text}"
    );
    assert!(!text.contains("Faltan: ATENEO_DOMAIN"));
    assert!(!path.exists());
}

#[test]
fn automatic_init_rejects_an_unknown_site_language() {
    let path = temp_path("init-auto-language");

    let output = ateneo_with(
        Some(&path),
        &["init"],
        &[
            ("ATENEO_DOMAIN", "demo.edu.ec"),
            (
                "ATENEO_DATABASE_URL",
                "postgres://nadie:clave@127.0.0.1:1/ninguna",
            ),
            ("ATENEO_SITE_LANGUAGE", "xx"),
        ],
    );

    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("«xx» no es un idioma disponible"), "{text}");
    assert!(!path.exists());
}

#[sqlx::test(migrations = false)]
async fn automatic_init_installs_from_variables(pool: PgPool) {
    let path = temp_path("init-auto");
    let url = database_url(&pool).await;

    let output = ateneo_with(
        Some(&path),
        &["init"],
        &[
            ("ATENEO_DOMAIN", "repositorio.demo.edu.ec"),
            ("ATENEO_DATABASE_URL", &url),
            ("ATENEO_TIMEZONE", "America/Guayaquil"),
        ],
    );

    assert!(output.status.success(), "{}", stderr(&output));
    assert_hides_password(&output, &url);
    let text = stderr(&output);
    assert!(!text.contains('\u{1b}'));
    assert!(!text.contains('┌'));
    assert!(text.contains("Conexión a PostgreSQL correcta"));
    let file = fs::read_to_string(&path).unwrap();
    assert!(file.contains("domain = \"repositorio.demo.edu.ec\""));
    assert!(!file.contains(":ateneo@"));
    let key = ateneo_core::config::encryption_key(&path).unwrap().unwrap();
    assert_eq!(key.id(), ateneo_core::config::FIRST_KEY_ID);
    let shown = format!(
        "{}{}",
        stderr(&output),
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(!shown.contains(key.to_base64().as_str()));
    assert_eq!(
        ateneo_core::settings::get_text(&pool, "site.timezone")
            .await
            .unwrap()
            .as_deref(),
        Some("America/Guayaquil")
    );
    assert_eq!(
        ateneo_core::settings::get_text(&pool, "site.language")
            .await
            .unwrap()
            .as_deref(),
        Some("es")
    );
    fs::remove_file(&path).unwrap();
}

#[sqlx::test(migrations = false)]
async fn automatic_init_reads_the_url_from_a_secret_file(pool: PgPool) {
    let path = temp_path("init-auto-secret");
    let secret = temp_path("init-auto-secret-url");
    let url = database_url(&pool).await;
    fs::write(&secret, format!("{url}\n")).unwrap();

    let output = ateneo_with(
        Some(&path),
        &["init"],
        &[
            ("ATENEO_DOMAIN", "demo.edu.ec"),
            ("ATENEO_DATABASE_URL_FILE", secret.to_str().unwrap()),
        ],
    );

    assert!(output.status.success(), "{}", stderr(&output));
    assert_hides_password(&output, &url);
    let zone = ateneo_core::settings::get_text(&pool, "site.timezone")
        .await
        .unwrap()
        .unwrap();
    assert!(!zone.is_empty());
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[sqlx::test(migrations = false)]
async fn automatic_init_ignores_empty_variables(pool: PgPool) {
    let path = temp_path("init-auto-empty");
    let secret = temp_path("init-auto-empty-url");
    let url = database_url(&pool).await;
    fs::write(&secret, format!("{url}\n")).unwrap();

    let output = ateneo_with(
        Some(&path),
        &["init"],
        &[
            ("ATENEO_DOMAIN", "demo.edu.ec"),
            ("ATENEO_DATABASE_URL", ""),
            ("ATENEO_DATABASE_URL_FILE", secret.to_str().unwrap()),
            ("ATENEO_SITE_LANGUAGE", ""),
            ("ATENEO_TIMEZONE", ""),
        ],
    );

    assert!(output.status.success(), "{}", stderr(&output));
    assert_hides_password(&output, &url);
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains("domain = \"demo.edu.ec\"")
    );
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[test]
fn automatic_init_treats_empty_variables_as_missing() {
    let path = temp_path("init-auto-all-empty");

    let output = ateneo_with(
        Some(&path),
        &["init"],
        &[
            ("ATENEO_DOMAIN", " "),
            ("ATENEO_DATABASE_URL", ""),
            ("ATENEO_DATABASE_URL_FILE", ""),
        ],
    );

    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(
        text.contains("Faltan: ATENEO_DOMAIN, ATENEO_DATABASE_URL o ATENEO_DATABASE_URL_FILE."),
        "{text}"
    );
    assert!(!text.contains("Faltan: ."));
    assert!(!path.exists());
}

#[sqlx::test(migrations = false)]
async fn automatic_init_creates_the_super_admin_from_variables(pool: PgPool) {
    let path = temp_path("init-auto-admin");
    let secret = secret_file(
        "init-auto-admin-password",
        format!("{ADMIN_PASSWORD}\r\n").as_bytes(),
    );
    let url = database_url(&pool).await;

    let output = init_with_admin_file(&path, &url, &secret);

    assert!(output.status.success(), "{}", stderr(&output));
    let text = shown(&output);
    assert!(!text.contains(ADMIN_PASSWORD), "{text}");
    assert!(
        text.contains("activa la verificación en dos pasos en los próximos 7 días"),
        "{text}"
    );
    assert!(!text.contains("Siguiente paso"), "{text}");
    assert_eq!(
        ateneo_core::settings::get_text(&pool, "site.state")
            .await
            .unwrap()
            .as_deref(),
        Some("fresh")
    );
    let (name, hash): (String, String) = sqlx::query_as(
        "SELECT u.display_name, u.password_hash FROM users u \
         JOIN user_emails e ON e.user_id = u.id WHERE e.email = 'admin@demo.edu.ec'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(name, "Ana Pérez");
    assert!(matches!(
        hashing::verify(ADMIN_PASSWORD, Some(&hash)).await.unwrap(),
        Verification::Verified { .. }
    ));
    assert_eq!(
        hashing::verify(&format!("{ADMIN_PASSWORD}\r\n"), Some(&hash))
            .await
            .unwrap(),
        Verification::Invalid
    );
    fs::remove_file(&path).unwrap();
    fs::remove_file(&secret).unwrap();
}

#[test]
fn automatic_init_lists_the_missing_admin_variables() {
    let path = temp_path("init-auto-admin-missing");

    let output = ateneo_with(
        Some(&path),
        &["init"],
        &[
            ("ATENEO_DOMAIN", "demo.edu.ec"),
            ("ATENEO_DATABASE_URL", NO_SERVER_URL),
            ("ATENEO_ADMIN_EMAIL", "admin@demo.edu.ec"),
        ],
    );

    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(
        text.contains("Faltan: ATENEO_ADMIN_NAME, ATENEO_ADMIN_PASSWORD_FILE."),
        "{text}"
    );
    assert!(!path.exists());
}

#[test]
fn automatic_init_rejects_a_weak_admin_password_before_connecting() {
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
        let path = temp_path(&format!("init-auto-weak-{name}"));
        let secret = secret_file(
            &format!("init-auto-weak-{name}-password"),
            password.as_bytes(),
        );

        let output = init_with_admin_file(&path, NO_SERVER_URL, &secret);

        assert!(!output.status.success(), "{name}");
        let text = shown(&output);
        assert!(
            text.contains("ATENEO_ADMIN_PASSWORD_FILE no sirve"),
            "{text}"
        );
        assert!(text.contains(reason), "{text}");
        assert!(!text.contains(password), "{text}");
        assert!(!text.contains("PostgreSQL"), "{text}");
        assert!(!path.exists());
        fs::remove_file(&secret).unwrap();
    }
}

#[test]
fn bad_password_files_are_reported_without_their_contents() {
    let path = temp_path("init-auto-bad-file");
    let missing = temp_path("init-auto-bad-file-missing");
    let empty = secret_file("init-auto-bad-file-empty", b"\n");
    let big = secret_file("init-auto-bad-file-big", &[b'x'; 5000]);

    for (file, reason) in [
        (
            &missing,
            "No existe el archivo de ATENEO_ADMIN_PASSWORD_FILE",
        ),
        (
            &empty,
            "El archivo de ATENEO_ADMIN_PASSWORD_FILE está vacío",
        ),
        (&big, "pesa más de 4 KiB"),
    ] {
        let output = init_with_admin_file(&path, NO_SERVER_URL, file);

        assert!(!output.status.success());
        let text = shown(&output);
        assert!(text.contains(reason), "{text}");
        assert!(text.contains(&file.display().to_string()), "{text}");
        assert!(!text.contains("xxxx"), "{text}");
        assert!(!path.exists());
    }
    fs::remove_file(&empty).unwrap();
    fs::remove_file(&big).unwrap();
}

#[test]
fn the_admin_password_variable_is_refused_without_showing_it() {
    let path = temp_path("init-password-variable");
    let secret = "valor-secreto-que-no-se-muestra";

    let output = ateneo_with(
        Some(&path),
        &["init"],
        &[
            ("ATENEO_DOMAIN", "demo.edu.ec"),
            ("ATENEO_DATABASE_URL", NO_SERVER_URL),
            ("ATENEO_ADMIN_PASSWORD", secret),
        ],
    );

    assert!(!output.status.success());
    let text = shown(&output);
    assert!(text.contains("No se usa ATENEO_ADMIN_PASSWORD"), "{text}");
    assert!(text.contains("ATENEO_ADMIN_PASSWORD_FILE"), "{text}");
    assert!(!text.contains(secret), "{text}");
    assert!(!path.exists());
}

#[sqlx::test(migrations = false)]
async fn automatic_init_with_a_taken_email_writes_no_file(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    let answers = ateneo_core::install::Install {
        domain: "repositorio.demo.edu.ec".into(),
        database: ateneo_core::install::DatabaseSource::Environment,
        site_language: "es".into(),
        timezone: "UTC".into(),
        timezone_pending: false,
    };
    let new = admin::NewAdmin {
        display_name: "Otra Persona",
        email: "ADMIN@demo.edu.ec",
        password: ADMIN_PASSWORD,
    };
    let first = admin::prepare(&new, "repositorio.demo.edu.ec")
        .await
        .unwrap()
        .unwrap();
    ateneo_core::install::save(&pool, &answers, Some(&first), OffsetDateTime::now_utc())
        .await
        .unwrap();
    let path = temp_path("init-auto-taken");
    let secret = secret_file("init-auto-taken-password", ADMIN_PASSWORD.as_bytes());
    let url = database_url(&pool).await;

    let output = init_with_admin_file(&path, &url, &secret);

    assert!(!output.status.success());
    let text = shown(&output);
    assert!(text.contains("Ese correo ya tiene una cuenta"), "{text}");
    assert!(text.contains("ateneo admin reset"), "{text}");
    assert!(!path.exists());
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(users, 1);
    fs::remove_file(&secret).unwrap();
}

#[test]
fn admin_without_subcommand_lists_create() {
    let help = stdout(&ateneo(None, &[]));
    assert!(help.contains("admin"), "{help}");

    let output = ateneo(None, &["admin"]);

    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("create"), "{text}");
    assert!(text.contains("super administrador"), "{text}");
}

#[test]
fn admin_create_without_config_points_to_init() {
    let path = temp_path("admin-no-config");

    let output = ateneo(Some(&path), &["admin", "create"]);

    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("Ejecuta primero `ateneo init`"), "{text}");
}

#[test]
fn admin_create_refuses_the_password_variable_without_showing_it() {
    let path = config_without_server("admin-password-variable");
    let secret = "valor-secreto-que-no-se-muestra";

    let output = ateneo_with(
        Some(&path),
        &["admin", "create"],
        &[("ATENEO_ADMIN_PASSWORD", secret)],
    );

    assert!(!output.status.success());
    let text = shown(&output);
    assert!(text.contains("No se usa ATENEO_ADMIN_PASSWORD"), "{text}");
    assert!(!text.contains(secret), "{text}");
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

#[sqlx::test(migrations = false)]
async fn automatic_init_rejects_an_unknown_timezone_without_writing(pool: PgPool) {
    let path = temp_path("init-auto-zone");
    let url = database_url(&pool).await;

    let output = ateneo_with(
        Some(&path),
        &["init"],
        &[
            ("ATENEO_DOMAIN", "demo.edu.ec"),
            ("ATENEO_DATABASE_URL", &url),
            ("ATENEO_TIMEZONE", "Marte/Olympus"),
        ],
    );

    assert!(!output.status.success());
    assert!(stderr(&output).contains("«Marte/Olympus» no es una zona horaria conocida"));
    assert!(!path.exists());
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.tables WHERE table_name = 'settings'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 0);
}

#[cfg(windows)]
#[test]
fn init_in_git_bash_recommends_winpty() {
    let path = temp_path("init-git-bash");

    let output = ateneo_with(Some(&path), &["init"], &[("MSYSTEM", "MINGW64")]);

    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(text.contains("winpty ateneo init"), "{text}");
    assert!(text.contains("Windows Terminal"));
    assert!(text.contains("Faltan: ATENEO_DOMAIN"), "{text}");
    assert!(!text.contains("docker compose exec"), "{text}");
    assert!(!path.exists());
}

#[cfg(windows)]
#[test]
fn config_in_git_bash_also_points_to_set() {
    let output = ateneo_with(None, &["config"], &[("MSYSTEM", "MINGW64")]);

    let text = stderr(&output);
    assert!(text.contains("winpty ateneo config"), "{text}");
    assert!(text.contains("config set"));
}

#[cfg(not(windows))]
#[test]
fn msystem_outside_windows_is_ignored() {
    let path = temp_path("init-msystem-unix");

    let output = ateneo_with(Some(&path), &["init"], &[("MSYSTEM", "MINGW64")]);

    let text = stderr(&output);
    assert!(!text.contains("winpty"), "{text}");
    assert!(text.contains("docker compose exec -it"), "{text}");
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
