// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use sqlx::PgPool;

#[sqlx::test(migrations = false)]
async fn migrations_create_central_tables(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT tablename::text FROM pg_tables \
         WHERE schemaname = 'public' AND tablename <> '_sqlx_migrations' \
         ORDER BY tablename",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(
        tables,
        [
            "audit_log",
            "file_texts",
            "files",
            "jobs",
            "login_attempts",
            "login_challenges",
            "module_migrations",
            "modules",
            "role_assignments",
            "role_permissions",
            "roles",
            "sessions",
            "settings",
            "storage_objects",
            "user_emails",
            "user_identities",
            "user_recovery_codes",
            "user_totp",
            "users",
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn status_lists_pending_then_applied_migrations(pool: PgPool) {
    let before = ateneo_core::db::status(&pool).await.unwrap();
    assert!(!before.server_version.is_empty());
    assert!(before.applied.is_empty());
    assert_eq!(
        before.pending.len(),
        ateneo_core::db::MIGRATOR.iter().count()
    );
    assert_eq!(before.pending[0].version, 1);

    ateneo_core::db::migrate(&pool).await.unwrap();

    let after = ateneo_core::db::status(&pool).await.unwrap();
    assert!(after.pending.is_empty());
    assert_eq!(after.applied.len(), before.pending.len());
    assert!(after.applied.iter().all(|migration| migration.success));
    assert_eq!(after.applied[0].description, before.pending[0].description);
}

#[sqlx::test(migrations = false)]
async fn migrations_can_run_twice(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    ateneo_core::db::migrate(&pool).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn settings_store_json_values(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();

    sqlx::query("INSERT INTO settings (key, value) VALUES ('site.name', '\"Repositorio\"')")
        .execute(&pool)
        .await
        .unwrap();

    let name: String =
        sqlx::query_scalar("SELECT value #>> '{}' FROM settings WHERE key = 'site.name'")
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(name, "Repositorio");
}

#[sqlx::test(migrations = false)]
async fn audit_log_rejects_unknown_actor_kind(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();

    let result =
        sqlx::query("INSERT INTO audit_log (actor_kind, action) VALUES ('robot', 'config.set')")
            .execute(&pool)
            .await;

    assert!(result.is_err());

    sqlx::query("INSERT INTO audit_log (actor_kind, action) VALUES ('console', 'config.set')")
        .execute(&pool)
        .await
        .unwrap();
}
