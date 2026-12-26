// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use sqlx::PgPool;

async fn migrated(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
}

async fn new_user(pool: &PgPool, name: &str) -> String {
    sqlx::query_scalar(
        "INSERT INTO users (kind, display_name) VALUES ('staff', $1) RETURNING id::text",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn add_email(pool: &PgPool, user: &str, email: &str, primary: bool) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO user_emails (user_id, email, is_primary) VALUES ($1::uuid, $2, $3)")
        .bind(user)
        .bind(email)
        .bind(primary)
        .execute(pool)
        .await
        .map(|_| ())
}

async fn role_id(pool: &PgPool, key: &str) -> String {
    sqlx::query_scalar("SELECT id::text FROM roles WHERE key = $1")
        .bind(key)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn count(pool: &PgPool, sql: &'static str, user: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(user)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "every call passes a result that is not used again"
)]
fn fails(result: sqlx::Result<impl Sized>) -> bool {
    result.is_err()
}

#[sqlx::test(migrations = false)]
async fn emails_are_unique_ignoring_case(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;
    let luis = new_user(&pool, "Luis Mora").await;

    add_email(&pool, &ana, "ana@demo.edu", true).await.unwrap();

    assert!(fails(add_email(&pool, &luis, "Ana@Demo.EDU", true).await));
}

#[sqlx::test(migrations = false)]
async fn an_account_has_one_primary_email(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;

    add_email(&pool, &ana, "ana@demo.edu", true).await.unwrap();
    add_email(&pool, &ana, "ana.perez@demo.edu", false)
        .await
        .unwrap();

    assert!(fails(add_email(&pool, &ana, "aperez@demo.edu", true).await));
}

#[sqlx::test(migrations = false)]
async fn emails_need_an_at_sign_and_no_spaces(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;
    let too_long = format!("{}@demo.edu", "a".repeat(246));

    for email in [
        "ana.demo.edu",
        "@demo.edu",
        "ana@",
        "ana @demo.edu",
        "ana@demo@edu",
        "ana\n@demo.edu",
        too_long.as_str(),
    ] {
        assert!(
            fails(add_email(&pool, &ana, email, false).await),
            "{email:?} should be rejected"
        );
    }

    let longest = format!("{}@demo.edu", "a".repeat(245));
    add_email(&pool, &ana, &longest, false).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn display_names_are_short_and_without_control_characters(pool: PgPool) {
    migrated(&pool).await;
    let insert = |name: String| {
        let pool = pool.clone();
        async move {
            sqlx::query("INSERT INTO users (kind, display_name) VALUES ('staff', $1)")
                .bind(name)
                .execute(&pool)
                .await
        }
    };

    assert!(fails(insert(String::new()).await));
    assert!(fails(insert("Ana\nPérez".to_string()).await));
    assert!(fails(insert("Ana\u{1b}[31m".to_string()).await));
    assert!(fails(insert("a".repeat(201)).await));
    insert("ñ".repeat(200)).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn users_accept_only_known_kinds_and_states(pool: PgPool) {
    migrated(&pool).await;

    assert!(fails(
        sqlx::query("INSERT INTO users (kind, display_name) VALUES ('robot', 'Ana')")
            .execute(&pool)
            .await
    ));
    assert!(fails(
        sqlx::query(
            "INSERT INTO users (kind, display_name, status) VALUES ('staff', 'Ana', 'paused')"
        )
        .execute(&pool)
        .await
    ));
    assert!(fails(
        sqlx::query(
            "INSERT INTO users (kind, display_name, status) VALUES ('staff', 'Ana', 'disabled')"
        )
        .execute(&pool)
        .await
    ));
    assert!(fails(
        sqlx::query(
            "INSERT INTO users (kind, display_name, disabled_at) VALUES ('staff', 'Ana', now())"
        )
        .execute(&pool)
        .await
    ));
    assert!(fails(
        sqlx::query(
            "INSERT INTO users (kind, display_name, password_hash) VALUES ('staff', 'Ana', '')"
        )
        .execute(&pool)
        .await
    ));

    sqlx::query(
        "INSERT INTO users (kind, display_name, status, disabled_at) \
         VALUES ('reader', 'Ana', 'disabled', now())",
    )
    .execute(&pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn identities_are_unique_per_provider(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;
    let luis = new_user(&pool, "Luis Mora").await;
    let insert = |user: String, provider: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO user_identities (user_id, provider, subject) VALUES ($1::uuid, $2, 'abc123')",
            )
            .bind(user)
            .bind(provider)
            .execute(&pool)
            .await
        }
    };

    insert(ana.clone(), "google").await.unwrap();
    insert(ana, "microsoft").await.unwrap();

    assert!(fails(insert(luis.clone(), "google").await));
    assert!(fails(insert(luis, "github").await));
}

#[sqlx::test(migrations = false)]
async fn totp_needs_a_twelve_byte_nonce_and_one_seed_per_account(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;
    let insert = |nonce_len: usize| {
        let pool = pool.clone();
        let ana = ana.clone();
        async move {
            sqlx::query(
                "INSERT INTO user_totp (user_id, secret_ciphertext, nonce, key_id) \
                 VALUES ($1::uuid, $2, $3, 1)",
            )
            .bind(ana)
            .bind(vec![7u8; 36])
            .bind(vec![1u8; nonce_len])
            .execute(&pool)
            .await
        }
    };

    assert!(fails(insert(11).await));
    assert!(fails(insert(13).await));
    insert(12).await.unwrap();
    assert!(fails(insert(12).await));
}

#[sqlx::test(migrations = false)]
async fn builtin_roles_have_their_permissions(pool: PgPool) {
    migrated(&pool).await;

    let rows: Vec<(String, String, bool, Vec<String>)> = sqlx::query_as(
        "SELECT r.key, r.name, r.is_builtin, \
                coalesce(array_agg(p.permission ORDER BY p.permission) \
                         FILTER (WHERE p.permission IS NOT NULL), '{}') \
         FROM roles r LEFT JOIN role_permissions p ON p.role_id = r.id \
         GROUP BY r.key, r.name, r.is_builtin ORDER BY r.key",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    let expected: Vec<(&str, &str, Vec<&str>)> = vec![
        (
            "admin",
            "Administrador",
            vec![
                "appearance.manage",
                "audit.view",
                "items.deposit",
                "items.edit_metadata",
                "items.publish",
                "items.review",
                "modules.manage",
                "settings.manage",
                "stats.view",
                "system.status.view",
                "users.manage",
            ],
        ),
        ("depositor", "Depositante", vec!["items.deposit"]),
        (
            "metadata_editor",
            "Editor de metadatos",
            vec!["items.edit_metadata"],
        ),
        ("reviewer", "Revisor", vec!["items.publish", "items.review"]),
        ("super_admin", "Super admin", vec![]),
    ];

    assert_eq!(rows.len(), expected.len());
    for ((key, name, builtin, permissions), (want_key, want_name, want_permissions)) in
        rows.iter().zip(expected)
    {
        assert_eq!(key, want_key);
        assert_eq!(name, want_name);
        assert!(builtin);
        assert_eq!(permissions, &want_permissions);
    }
}

#[sqlx::test(migrations = false)]
async fn custom_roles_have_no_key_and_unique_names(pool: PgPool) {
    migrated(&pool).await;

    assert!(fails(
        sqlx::query("INSERT INTO roles (key, name) VALUES ('cataloger', 'Catalogador')")
            .execute(&pool)
            .await
    ));
    assert!(fails(
        sqlx::query("INSERT INTO roles (name, is_builtin) VALUES ('Catalogador', true)")
            .execute(&pool)
            .await
    ));
    assert!(fails(
        sqlx::query("INSERT INTO roles (name) VALUES ('REVISOR')")
            .execute(&pool)
            .await
    ));

    sqlx::query("INSERT INTO roles (name) VALUES ('Catalogador')")
        .execute(&pool)
        .await
        .unwrap();
}

#[sqlx::test(migrations = false)]
async fn permissions_must_look_like_catalog_keys(pool: PgPool) {
    migrated(&pool).await;
    let role: String =
        sqlx::query_scalar("INSERT INTO roles (name) VALUES ('Catalogador') RETURNING id::text")
            .fetch_one(&pool)
            .await
            .unwrap();
    let grant = |permission: &'static str| {
        let pool = pool.clone();
        let role = role.clone();
        async move {
            sqlx::query("INSERT INTO role_permissions (role_id, permission) VALUES ($1::uuid, $2)")
                .bind(role)
                .bind(permission)
                .execute(&pool)
                .await
        }
    };

    for permission in [
        "Users.Manage",
        "users",
        "users.manage;drop",
        "users.",
        ".manage",
        "",
    ] {
        assert!(
            fails(grant(permission).await),
            "{permission:?} should be rejected"
        );
    }

    grant("items.edit_metadata").await.unwrap();
    grant("system.status.view").await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn assigned_roles_cannot_be_deleted(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;
    let reviewer = role_id(&pool, "reviewer").await;

    sqlx::query("INSERT INTO role_assignments (user_id, role_id) VALUES ($1::uuid, $2::uuid)")
        .bind(&ana)
        .bind(&reviewer)
        .execute(&pool)
        .await
        .unwrap();

    assert!(fails(
        sqlx::query("DELETE FROM roles WHERE id = $1::uuid")
            .bind(&reviewer)
            .execute(&pool)
            .await
    ));
}

async fn insert_session(
    pool: &PgPool,
    user: &str,
    token_len: usize,
    token_byte: u8,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, expires_at) \
         VALUES ($1, $2::uuid, now() + interval '12 hours')",
    )
    .bind(vec![token_byte; token_len])
    .bind(user)
    .execute(pool)
    .await
    .map(|_| ())
}

#[sqlx::test(migrations = false)]
async fn sessions_store_a_unique_32_byte_hash(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;

    assert!(fails(insert_session(&pool, &ana, 31, 1).await));
    assert!(fails(insert_session(&pool, &ana, 33, 1).await));
    insert_session(&pool, &ana, 32, 1).await.unwrap();
    assert!(fails(insert_session(&pool, &ana, 32, 1).await));
}

#[sqlx::test(migrations = false)]
async fn session_closing_needs_a_date_and_a_known_reason(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;
    insert_session(&pool, &ana, 32, 2).await.unwrap();
    let close = |revoked: bool, reason: Option<&'static str>| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "UPDATE sessions SET revoked_at = CASE WHEN $1 THEN now() END, revoke_reason = $2",
            )
            .bind(revoked)
            .bind(reason)
            .execute(&pool)
            .await
        }
    };

    assert!(fails(close(false, Some("logout")).await));
    assert!(fails(close(true, None).await));
    assert!(fails(close(true, Some("bored")).await));

    for reason in [
        "logout",
        "expired",
        "replaced",
        "oldest",
        "disabled",
        "password",
        "two_factor",
        "admin",
        "reset",
    ] {
        close(true, Some(reason)).await.unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn user_agents_are_at_most_256_characters(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;
    let insert = |agent: String, byte: u8| {
        let pool = pool.clone();
        let ana = ana.clone();
        async move {
            sqlx::query(
                "INSERT INTO sessions (token_hash, user_id, expires_at, user_agent) \
                 VALUES ($1, $2::uuid, now(), $3)",
            )
            .bind(vec![byte; 32])
            .bind(ana)
            .bind(agent)
            .execute(&pool)
            .await
        }
    };

    assert!(fails(insert("a".repeat(257), 3).await));
    insert("ñ".repeat(256), 4).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn login_attempts_need_a_32_byte_email_hash_and_a_known_factor(pool: PgPool) {
    migrated(&pool).await;
    let insert = |hash_len: usize, factor: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO login_attempts (email_hash, ip, success, factor) \
                 VALUES ($1, '192.0.2.10', false, $2)",
            )
            .bind(vec![9u8; hash_len])
            .bind(factor)
            .execute(&pool)
            .await
        }
    };

    assert!(fails(insert(31, "password").await));
    assert!(fails(insert(32, "sms").await));
    for factor in ["password", "totp", "recovery_code"] {
        insert(32, factor).await.unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn deleting_an_account_removes_its_data_but_keeps_login_history(pool: PgPool) {
    migrated(&pool).await;
    let ana = new_user(&pool, "Ana Pérez").await;
    let luis = new_user(&pool, "Luis Mora").await;
    let reviewer = role_id(&pool, "reviewer").await;

    add_email(&pool, &ana, "ana@demo.edu", true).await.unwrap();
    sqlx::query(
        "INSERT INTO user_identities (user_id, provider, subject) VALUES ($1::uuid, 'google', 'x')",
    )
    .bind(&ana)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO user_totp (user_id, secret_ciphertext, nonce, key_id) \
         VALUES ($1::uuid, '\\x01', '\\x000000000000000000000000', 1)",
    )
    .bind(&ana)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO user_recovery_codes (user_id, slot, code_hash) VALUES ($1::uuid, 0, 'h')",
    )
    .bind(&ana)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO role_assignments (user_id, role_id) VALUES ($1::uuid, $2::uuid)")
        .bind(&ana)
        .bind(&reviewer)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO role_assignments (user_id, role_id, assigned_by) \
         VALUES ($1::uuid, $2::uuid, $3::uuid)",
    )
    .bind(&luis)
    .bind(&reviewer)
    .bind(&ana)
    .execute(&pool)
    .await
    .unwrap();
    insert_session(&pool, &ana, 32, 5).await.unwrap();
    sqlx::query(
        "INSERT INTO login_attempts (email_hash, user_id, success, factor) \
         VALUES ($1, $2::uuid, true, 'password')",
    )
    .bind(vec![6u8; 32])
    .bind(&ana)
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query("DELETE FROM users WHERE id = $1::uuid")
        .bind(&ana)
        .execute(&pool)
        .await
        .unwrap();

    for (table, sql) in [
        (
            "user_emails",
            "SELECT count(*) FROM user_emails WHERE user_id = $1::uuid",
        ),
        (
            "user_identities",
            "SELECT count(*) FROM user_identities WHERE user_id = $1::uuid",
        ),
        (
            "user_totp",
            "SELECT count(*) FROM user_totp WHERE user_id = $1::uuid",
        ),
        (
            "user_recovery_codes",
            "SELECT count(*) FROM user_recovery_codes WHERE user_id = $1::uuid",
        ),
        (
            "role_assignments",
            "SELECT count(*) FROM role_assignments WHERE user_id = $1::uuid",
        ),
        (
            "sessions",
            "SELECT count(*) FROM sessions WHERE user_id = $1::uuid",
        ),
    ] {
        let left = count(&pool, sql, &ana).await;
        assert_eq!(left, 0, "{table} still has rows of the deleted account");
    }

    let history: i64 =
        sqlx::query_scalar("SELECT count(*) FROM login_attempts WHERE user_id IS NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(history, 1);

    let assigned_by: Option<String> = sqlx::query_scalar(
        "SELECT assigned_by::text FROM role_assignments WHERE user_id = $1::uuid",
    )
    .bind(&luis)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(assigned_by, None);
}

#[sqlx::test(migrations = false)]
async fn audit_log_only_accepts_new_entries(pool: PgPool) {
    migrated(&pool).await;

    sqlx::query("INSERT INTO audit_log (actor_kind, action) VALUES ('console', 'admin.create')")
        .execute(&pool)
        .await
        .unwrap();

    for statement in [
        "UPDATE audit_log SET action = 'admin.reset'",
        "DELETE FROM audit_log",
        "TRUNCATE audit_log",
    ] {
        let error = sqlx::query(statement).execute(&pool).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("audit_log only accepts new entries"),
            "{statement}: {error}"
        );
    }

    let entries: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(entries, 1);
}
