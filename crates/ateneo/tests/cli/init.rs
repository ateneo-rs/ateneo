// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::Path;
use std::process::Output;

use ateneo_core::auth::admin;
use ateneo_core::auth::hashing::{self, Verification};
use ateneo_core::auth::password::Password;
use ateneo_core::module::Registry;
use sqlx::PgPool;
use sqlx::types::time::OffsetDateTime;

use crate::{
    ADMIN_PASSWORD, NO_SERVER_URL, ateneo, ateneo_with, database_url, secret_file, shown, stderr,
    stdout, temp_path,
};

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
        password: &Password::new(ADMIN_PASSWORD),
    };
    let first = admin::prepare(&new, "repositorio.demo.edu.ec")
        .await
        .unwrap()
        .unwrap();
    let now = OffsetDateTime::now_utc();
    ateneo_core::install::save(&pool, &answers, Some(&first), &Registry::default(), now)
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

#[cfg(not(windows))]
#[test]
fn msystem_outside_windows_is_ignored() {
    let path = temp_path("init-msystem-unix");

    let output = ateneo_with(Some(&path), &["init"], &[("MSYSTEM", "MINGW64")]);

    let text = stderr(&output);
    assert!(!text.contains("winpty"), "{text}");
    assert!(text.contains("docker compose exec -it"), "{text}");
}
