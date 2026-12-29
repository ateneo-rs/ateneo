// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::net::IpAddr;
use std::time::Duration;

use ateneo_core::auth::admin::{
    self, Account, Found, Invalid, NewAdmin, NewPassword, Outcome, Report, ResetOutcome, SuperAdmin,
};
use ateneo_core::auth::context::Kind;
use ateneo_core::auth::keys::{EncryptionKey, LoginEmailKey};
use ateneo_core::auth::login::{self, LoginOutcome};
use ateneo_core::auth::password::Password;
use ateneo_core::auth::policy::Problem;
use ateneo_core::auth::session::Client;
use ateneo_core::auth::{authz, mfa};
use ateneo_core::install::{self, DatabaseSource, Install};
use ateneo_core::module::Registry;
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
    install::save(pool, &answers, None, &Registry::default(), now())
        .await
        .unwrap();
}

async fn prepare(name: &str, email: &str, password: &str) -> Result<Account, Invalid> {
    let new = NewAdmin {
        display_name: name,
        email,
        password: &Password::new(password),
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

    let password = Password::new(PASSWORD);
    let outcome = login::login(&pool, &key, EMAIL, &password, client, now())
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

const NEW_PASSWORD: &str = "faroles verdes junto al rio";

fn login_key() -> LoginEmailKey {
    EncryptionKey::new(1, [7u8; 32]).login_email_key()
}

fn client() -> Client<'static> {
    Client {
        ip: Some(IpAddr::from([10, 0, 0, 1])),
        user_agent: None,
    }
}

async fn log_in(pool: &PgPool, password: &str, at: OffsetDateTime) -> LoginOutcome {
    let password = Password::new(password);
    login::login(pool, &login_key(), EMAIL, &password, client(), at)
        .await
        .unwrap()
}

async fn found(pool: &PgPool, email: &str) -> SuperAdmin {
    match admin::find(pool, email, now()).await.unwrap() {
        Found::SuperAdmin(account) => account,
        other => panic!("expected a super admin, got {other:?}"),
    }
}

async fn new_password(account: &SuperAdmin) -> NewPassword {
    admin::prepare_password(&Password::new(NEW_PASSWORD), DOMAIN, account)
        .await
        .unwrap()
        .unwrap()
}

async fn with_two_factor_and_failures(pool: &PgPool, user_id: Uuid) {
    let outcome = log_in(pool, PASSWORD, now()).await;
    assert!(matches!(outcome, LoginOutcome::Success(_)), "{outcome:?}");
    for _ in 0..3 {
        let outcome = log_in(pool, "una clave que no es la buena", now()).await;
        assert!(matches!(outcome, LoginOutcome::Failure), "{outcome:?}");
    }
    sqlx::query(
        "INSERT INTO user_totp (user_id, secret_ciphertext, nonce, key_id, confirmed_at) \
         VALUES ($1, '\\x01', '\\x000000000000000000000000', 1, $2)",
    )
    .bind(user_id)
    .bind(now())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO user_recovery_codes (user_id, slot, code_hash) VALUES ($1, 0, 'a'), ($1, 1, 'b')",
    )
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO login_challenges (token_hash, user_id, created_at, expires_at) \
         VALUES ($1, $2, $3, $3 + interval '5 minutes')",
    )
    .bind(vec![9u8; 32])
    .bind(user_id)
    .bind(now())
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
    count(
        pool,
        "SELECT count(*) FROM login_attempts WHERE NOT success",
    )
    .await
}

async fn reset_details(pool: &PgPool) -> Value {
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'admin.reset'")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn reset_changes_the_password_and_clears_two_factor_sessions_and_failures(pool: PgPool) {
    installed(&pool).await;
    let (user_id, _) = created(create(&pool, EMAIL).await);
    with_two_factor_and_failures(&pool, user_id).await;
    let account = found(&pool, "ADMIN@demo.edu.ec").await;
    assert!(account.two_factor);
    assert_eq!(account.open_sessions, 1);
    let key = login_key();

    let outcome = admin::reset_super_admin(
        &pool,
        Some(&key),
        user_id,
        &new_password(&account).await,
        now(),
    )
    .await
    .unwrap();

    assert_eq!(
        outcome,
        ResetOutcome::Done(Report {
            closed_sessions: 1,
            two_factor_removed: true,
            cleared_attempts: Some(3),
        })
    );
    for sql in [
        "SELECT count(*) FROM user_totp WHERE user_id = $1",
        "SELECT count(*) FROM user_recovery_codes WHERE user_id = $1",
        "SELECT count(*) FROM login_challenges WHERE user_id = $1",
        "SELECT count(*) FROM sessions WHERE user_id = $1 AND revoked_at IS NULL",
    ] {
        assert_eq!(user_count(&pool, sql, user_id).await, 0, "{sql}");
    }
    assert_eq!(
        user_count(
            &pool,
            "SELECT count(*) FROM sessions WHERE user_id = $1 AND revoke_reason = 'reset'",
            user_id
        )
        .await,
        1
    );
    assert_eq!(failed_attempts(&pool).await, 0);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM login_attempts WHERE success").await,
        1
    );
    assert_eq!(
        reset_details(&pool).await,
        json!({ "closed_sessions": 1, "two_factor_removed": true, "cleared_attempts": 3 })
    );

    let later = now() + Duration::from_secs(60);
    let old = log_in(&pool, PASSWORD, later).await;
    assert!(matches!(old, LoginOutcome::Failure), "{old:?}");
    let new = log_in(&pool, NEW_PASSWORD, later).await;
    assert!(matches!(new, LoginOutcome::Success(_)), "{new:?}");
}

#[sqlx::test(migrations = false)]
async fn without_a_key_the_reset_keeps_the_failed_attempts(pool: PgPool) {
    installed(&pool).await;
    let (user_id, _) = created(create(&pool, EMAIL).await);
    with_two_factor_and_failures(&pool, user_id).await;
    let account = found(&pool, EMAIL).await;

    let outcome =
        admin::reset_super_admin(&pool, None, user_id, &new_password(&account).await, now())
            .await
            .unwrap();

    assert_eq!(
        outcome,
        ResetOutcome::Done(Report {
            closed_sessions: 1,
            two_factor_removed: true,
            cleared_attempts: None,
        })
    );
    assert_eq!(failed_attempts(&pool).await, 3);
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
        reset_details(&pool).await,
        json!({ "closed_sessions": 1, "two_factor_removed": true, "cleared_attempts": null })
    );
}

#[sqlx::test(migrations = false)]
async fn the_grace_starts_again_after_a_reset(pool: PgPool) {
    installed(&pool).await;
    let (user_id, _) = created(create(&pool, EMAIL).await);
    let account = found(&pool, EMAIL).await;
    let later = now() + Duration::from_hours(30 * 24);
    let mut conn = pool.acquire().await.unwrap();
    let principal = authz::grants(&mut conn, user_id).await.unwrap();
    assert_eq!(
        mfa::state(&mut conn, &principal, later).await.unwrap(),
        mfa::State::Overdue
    );

    admin::reset_super_admin(&pool, None, user_id, &new_password(&account).await, later)
        .await
        .unwrap();

    assert_eq!(
        mfa::state(&mut conn, &principal, later).await.unwrap(),
        mfa::State::Grace {
            days_left: mfa::GRACE_DAYS
        }
    );
}

#[sqlx::test(migrations = false)]
async fn only_an_active_super_admin_is_reset(pool: PgPool) {
    installed(&pool).await;
    let (disabled, _) = created(create(&pool, EMAIL).await);
    let password = new_password(&found(&pool, EMAIL).await).await;
    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(disabled)
        .execute(&pool)
        .await
        .unwrap();
    let staff: Uuid = sqlx::query_scalar(
        "INSERT INTO users (kind, display_name) VALUES ('staff', 'Luis Mora') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO user_emails (user_id, email, is_primary) VALUES ($1, 'luis@demo.edu.ec', true)",
    )
    .bind(staff)
    .execute(&pool)
    .await
    .unwrap();
    let hash_before: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(disabled)
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(
        admin::find(&pool, EMAIL, now()).await.unwrap(),
        Found::Disabled
    );
    assert_eq!(
        admin::find(&pool, "luis@demo.edu.ec", now()).await.unwrap(),
        Found::NotSuperAdmin
    );
    assert_eq!(
        admin::find(&pool, "nadie@demo.edu.ec", now())
            .await
            .unwrap(),
        Found::Missing
    );
    let key = login_key();
    for (user_id, expected) in [
        (disabled, ResetOutcome::Disabled),
        (staff, ResetOutcome::NotSuperAdmin),
        (Uuid::nil(), ResetOutcome::Missing),
    ] {
        assert_eq!(
            admin::reset_super_admin(&pool, Some(&key), user_id, &password, now())
                .await
                .unwrap(),
            expected
        );
    }

    let hash_after: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(disabled)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(hash_after, hash_before);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM audit_log WHERE action = 'admin.reset'"
        )
        .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn the_list_holds_only_active_super_admins(pool: PgPool) {
    installed(&pool).await;
    let (first, _) = created(create(&pool, EMAIL).await);
    created(create(&pool, "emergencia@demo.edu.ec").await);
    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(first)
        .execute(&pool)
        .await
        .unwrap();

    let listed = admin::super_admins(&pool, now()).await.unwrap();

    let emails: Vec<&str> = listed
        .iter()
        .map(|account| account.email.as_str())
        .collect();
    assert_eq!(emails, ["emergencia@demo.edu.ec"]);
    assert!(!listed[0].two_factor);
    assert_eq!(listed[0].open_sessions, 0);
}

#[sqlx::test(migrations = false)]
async fn the_reset_password_follows_the_policy_and_stays_out_of_the_audit(pool: PgPool) {
    installed(&pool).await;
    let (user_id, _) = created(create(&pool, EMAIL).await);
    let account = found(&pool, EMAIL).await;
    for (password, problem) in [
        ("corta", Problem::TooShort),
        (
            "la clave de perez es larga",
            Problem::ContainsContextWord(Kind::Name),
        ),
        (
            "entrar a demo.edu.ec rapido",
            Problem::ContainsContextWord(Kind::Domain),
        ),
    ] {
        assert_eq!(
            admin::prepare_password(&Password::new(password), DOMAIN, &account)
                .await
                .unwrap()
                .err(),
            Some(problem),
            "{password}"
        );
    }

    admin::reset_super_admin(&pool, None, user_id, &new_password(&account).await, now())
        .await
        .unwrap();

    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let rows: Vec<String> = sqlx::query_scalar("SELECT audit_log::text FROM audit_log")
        .fetch_all(&pool)
        .await
        .unwrap();
    for row in rows {
        assert!(!row.contains(NEW_PASSWORD), "{row}");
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
