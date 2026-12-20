// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use ateneo_core::auth::admin::{self, Account, Invalid, NewAdmin, Outcome};
use ateneo_core::auth::context::Kind;
use ateneo_core::auth::keys::EncryptionKey;
use ateneo_core::auth::login::{self, LoginOutcome};
use ateneo_core::auth::policy::Problem;
use ateneo_core::auth::session::Client;
use ateneo_core::install::{self, DatabaseSource, Install};
use ateneo_core::settings;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;

const DOMAIN: &str = "repositorio.demo.edu.ec";
const NAME: &str = "Ana Pérez";
const EMAIL: &str = "admin@demo.edu.ec";
const PASSWORD: &str = "nubes moradas sobre quito";

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap()
}

async fn installed(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
    let answers = Install {
        domain: DOMAIN.into(),
        database: DatabaseSource::Docker,
        site_language: "es".into(),
        timezone: "America/Guayaquil".into(),
        timezone_pending: false,
    };
    install::save(pool, &answers, None, now()).await.unwrap();
}

async fn prepare(name: &str, email: &str, password: &str) -> Result<Account, Invalid> {
    let new = NewAdmin {
        display_name: name,
        email,
        password,
    };
    admin::prepare(&new, DOMAIN).await.unwrap()
}

async fn account(email: &str) -> Account {
    prepare(NAME, email, PASSWORD).await.unwrap()
}

async fn create(pool: &PgPool, email: &str) -> Outcome {
    admin::create_super_admin(pool, &account(email).await, now())
        .await
        .unwrap()
}

fn created(outcome: Outcome) -> (Uuid, i64) {
    match outcome {
        Outcome::Created {
            user_id,
            other_super_admins,
        } => (user_id, other_super_admins),
        other => panic!("expected a new account, got {other:?}"),
    }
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
async fn creates_the_account_role_grace_and_audit(pool: PgPool) {
    installed(&pool).await;

    let (user_id, others) = created(create(&pool, EMAIL).await);

    assert_eq!(others, 0);
    let (kind, status, name, changed, since): (
        String,
        String,
        String,
        Option<OffsetDateTime>,
        Option<OffsetDateTime>,
    ) = sqlx::query_as(
        "SELECT kind, status, display_name, password_changed_at, mfa_required_since \
         FROM users WHERE id = $1",
    )
    .bind(user_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(kind, "staff");
    assert_eq!(status, "active");
    assert_eq!(name, NAME);
    assert_eq!(changed, Some(now()));
    assert_eq!(since, Some(now()));

    let (email, primary, verified): (String, bool, Option<OffsetDateTime>) =
        sqlx::query_as("SELECT email, is_primary, verified_at FROM user_emails WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(email, EMAIL);
    assert!(primary);
    assert_eq!(verified, None);

    let (role, assigned_by): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT r.key, ra.assigned_by FROM role_assignments ra \
         JOIN roles r ON r.id = ra.role_id WHERE ra.user_id = $1",
    )
    .bind(user_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(role, "super_admin");
    assert_eq!(assigned_by, None);

    let (actor, actor_id, target_type, target_id, details): (
        String,
        Option<Uuid>,
        Option<String>,
        Option<String>,
        Value,
    ) = sqlx::query_as(
        "SELECT actor_kind, actor_id, target_type, target_id, details \
         FROM audit_log WHERE action = 'admin.create'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(actor, "console");
    assert_eq!(actor_id, None);
    assert_eq!(target_type.as_deref(), Some("user"));
    assert_eq!(target_id, Some(user_id.to_string()));
    assert_eq!(details, json!({ "other_super_admins": 0 }));
}

#[sqlx::test(migrations = false)]
async fn the_first_account_leaves_fresh_and_the_next_counts_the_others(pool: PgPool) {
    installed(&pool).await;
    assert_eq!(state(&pool).await.as_deref(), Some("install_incomplete"));

    created(create(&pool, EMAIL).await);
    assert_eq!(state(&pool).await.as_deref(), Some("fresh"));

    let (_, others) = created(create(&pool, "emergencia@demo.edu.ec").await);
    assert_eq!(others, 1);
    assert_eq!(state(&pool).await.as_deref(), Some("fresh"));
    let details: Value = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'admin.create' ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(details, json!({ "other_super_admins": 1 }));
}

#[sqlx::test(migrations = false)]
async fn disabled_super_admins_are_not_counted(pool: PgPool) {
    installed(&pool).await;
    let (first, _) = created(create(&pool, EMAIL).await);
    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();

    let (_, others) = created(create(&pool, "emergencia@demo.edu.ec").await);

    assert_eq!(others, 0);
}

#[sqlx::test(migrations = false)]
async fn active_super_admins_counts_only_active_accounts(pool: PgPool) {
    installed(&pool).await;
    assert_eq!(admin::active_super_admins(&pool).await.unwrap(), 0);

    let (first, _) = created(create(&pool, EMAIL).await);
    created(create(&pool, "emergencia@demo.edu.ec").await);
    assert_eq!(admin::active_super_admins(&pool).await.unwrap(), 2);

    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(admin::active_super_admins(&pool).await.unwrap(), 1);
}

#[sqlx::test(migrations = false)]
async fn an_emergency_account_keeps_a_published_site(pool: PgPool) {
    installed(&pool).await;
    created(create(&pool, EMAIL).await);
    settings::set(&pool, settings::SITE_STATE, &json!("published"))
        .await
        .unwrap();

    created(create(&pool, "emergencia@demo.edu.ec").await);

    assert_eq!(state(&pool).await.as_deref(), Some("published"));
}

#[sqlx::test(migrations = false)]
async fn a_taken_email_in_other_case_writes_nothing(pool: PgPool) {
    installed(&pool).await;
    created(create(&pool, EMAIL).await);
    let users = count(&pool, "SELECT count(*) FROM users").await;
    let audit = count(&pool, "SELECT count(*) FROM audit_log").await;

    assert_eq!(
        create(&pool, "  ADMIN@Demo.edu.ec ").await,
        Outcome::EmailTaken
    );

    assert_eq!(count(&pool, "SELECT count(*) FROM users").await, users);
    assert_eq!(count(&pool, "SELECT count(*) FROM audit_log").await, audit);
}

#[sqlx::test(migrations = false)]
async fn parallel_accounts_with_one_email_create_only_one(pool: PgPool) {
    installed(&pool).await;
    let first = account(EMAIL).await;
    let second = account("Admin@demo.edu.ec").await;

    let (a, b) = tokio::join!(
        admin::create_super_admin(&pool, &first, now()),
        admin::create_super_admin(&pool, &second, now()),
    );

    let outcomes = [a.unwrap(), b.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Outcome::Created { .. }))
            .count(),
        1
    );
    assert!(outcomes.contains(&Outcome::EmailTaken));
    assert_eq!(count(&pool, "SELECT count(*) FROM users").await, 1);
}

#[sqlx::test(migrations = false)]
async fn without_an_install_nothing_is_created(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();

    assert_eq!(create(&pool, EMAIL).await, Outcome::NotInstalled);

    assert_eq!(count(&pool, "SELECT count(*) FROM users").await, 0);
    assert_eq!(count(&pool, "SELECT count(*) FROM audit_log").await, 0);
    assert_eq!(state(&pool).await, None);
}

#[sqlx::test(migrations = false)]
async fn the_new_account_can_log_in(pool: PgPool) {
    installed(&pool).await;
    created(create(&pool, EMAIL).await);
    let key = EncryptionKey::new(1, [7u8; 32]).login_email_key();
    let client = Client {
        ip: None,
        user_agent: None,
    };

    let outcome = login::login(&pool, &key, EMAIL, PASSWORD, client, now())
        .await
        .unwrap();

    assert!(matches!(outcome, LoginOutcome::Success(_)), "{outcome:?}");
}

#[sqlx::test(migrations = false)]
async fn the_audit_never_holds_the_password_or_its_hash(pool: PgPool) {
    installed(&pool).await;
    let (user_id, _) = created(create(&pool, EMAIL).await);
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .unwrap();

    let rows: Vec<String> = sqlx::query_scalar("SELECT audit_log::text FROM audit_log")
        .fetch_all(&pool)
        .await
        .unwrap();

    assert!(!rows.is_empty());
    for row in rows {
        assert!(!row.contains(PASSWORD), "{row}");
        assert!(!row.contains(&hash), "{row}");
        assert!(!row.contains(EMAIL), "{row}");
        assert!(!row.contains(NAME), "{row}");
    }
}

#[test]
fn names_are_trimmed_and_checked() {
    assert_eq!(admin::clean_name("  Ana Pérez "), Some("Ana Pérez".into()));
    assert_eq!(admin::clean_name("   "), None);
    assert_eq!(admin::clean_name("Ana\u{7}Pérez"), None);
    assert_eq!(admin::clean_name("Ana\nPérez"), None);
    assert!(admin::clean_name(&"a".repeat(admin::NAME_MAX_CHARS)).is_some());
    assert_eq!(
        admin::clean_name(&"a".repeat(admin::NAME_MAX_CHARS + 1)),
        None
    );
}

#[test]
fn emails_are_trimmed_and_keep_their_case() {
    assert_eq!(
        admin::clean_email(" Ana.Perez@Demo.edu.ec "),
        Some("Ana.Perez@Demo.edu.ec".into())
    );
    for wrong in [
        "",
        "ana",
        "@demo.edu.ec",
        "ana@",
        "ana@@demo.edu.ec",
        "ana@demo@edu.ec",
        "ana perez@demo.edu.ec",
        "ana\u{7}@demo.edu.ec",
    ] {
        assert_eq!(admin::clean_email(wrong), None, "{wrong:?}");
    }
    let host = "@demo.edu.ec";
    let longest = format!("{}{host}", "a".repeat(admin::EMAIL_MAX_CHARS - host.len()));
    assert!(admin::clean_email(&longest).is_some());
    let too_long = format!("a{longest}");
    assert_eq!(admin::clean_email(&too_long), None);
}

#[tokio::test]
async fn prepare_checks_name_then_email_then_password() {
    assert_eq!(prepare(" ", "x", "corta").await.err(), Some(Invalid::Name));
    assert_eq!(
        prepare(NAME, "x", "corta").await.err(),
        Some(Invalid::Email)
    );
    assert_eq!(
        prepare(NAME, EMAIL, "corta").await.err(),
        Some(Invalid::Password(Problem::TooShort))
    );
    assert_eq!(
        prepare(NAME, EMAIL, &"a".repeat(257)).await.err(),
        Some(Invalid::Password(Problem::TooLong))
    );
    assert_eq!(
        prepare(NAME, EMAIL, "123456789012345").await.err(),
        Some(Invalid::Password(Problem::Common))
    );
}

#[tokio::test]
async fn the_password_cannot_contain_the_name_email_domain_or_ateneo() {
    for (password, kind) in [
        ("la clave de perez es larga", Kind::Name),
        ("mi correo admin es secreto", Kind::Email),
        ("clave del demo repositorio", Kind::Ateneo),
        ("entrar a demo.edu.ec rapido", Kind::Domain),
    ] {
        assert_eq!(
            prepare(NAME, EMAIL, password).await.err(),
            Some(Invalid::Password(Problem::ContainsContextWord(kind))),
            "{password}"
        );
    }
    assert!(prepare(NAME, EMAIL, PASSWORD).await.is_ok());
}
