// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::time::Duration;

use ateneo_core::auth::authz::{self, Check};
use ateneo_core::auth::permission::Permission;
use ateneo_core::auth::roles::{self, AccountStatus, RoleOutcome};
use ateneo_core::auth::session::{self, Client};
use serde_json::Value;
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use tokio::task::JoinSet;

fn at(seconds: u64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap() + Duration::from_secs(seconds)
}

async fn setup(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
}

async fn person(pool: &PgPool, name: &str, kind: &str) -> Uuid {
    sqlx::query_scalar("INSERT INTO users (kind, display_name) VALUES ($1, $2) RETURNING id")
        .bind(kind)
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn builtin(pool: &PgPool, key: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM roles WHERE key = $1")
        .bind(key)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn give(pool: &PgPool, user_id: Uuid, role_id: Uuid) {
    sqlx::query("INSERT INTO role_assignments (user_id, role_id) VALUES ($1, $2)")
        .bind(user_id)
        .bind(role_id)
        .execute(pool)
        .await
        .unwrap();
}

async fn custom(pool: &PgPool, name: &str, permissions: &[Permission]) -> Uuid {
    let id: Uuid = sqlx::query_scalar("INSERT INTO roles (name) VALUES ($1) RETURNING id")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap();
    for permission in permissions {
        sqlx::query("INSERT INTO role_permissions (role_id, permission) VALUES ($1, $2)")
            .bind(id)
            .bind(permission.as_str())
            .execute(pool)
            .await
            .unwrap();
    }
    id
}

async fn open_session(pool: &PgPool, user_id: Uuid) -> String {
    let mut tx = pool.begin().await.unwrap();
    let new = session::create(&mut tx, user_id, false, Client::default(), at(0))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    new.token.to_text().to_string()
}

async fn with_role(pool: &PgPool, name: &str, key: &str) -> (Uuid, String) {
    let id = person(pool, name, "staff").await;
    give(pool, id, builtin(pool, key).await).await;
    (id, open_session(pool, id).await)
}

async fn has_role(pool: &PgPool, user_id: Uuid, role_id: Uuid) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM role_assignments WHERE user_id = $1 AND role_id = $2)",
    )
    .bind(user_id)
    .bind(role_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn active_super_admins(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM role_assignments ra \
         JOIN roles r ON r.id = ra.role_id JOIN users u ON u.id = ra.user_id \
         WHERE r.key = 'super_admin' AND u.status = 'active'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn audit_details(pool: &PgPool, action: &str) -> Vec<Value> {
    sqlx::query_scalar("SELECT details FROM audit_log WHERE action = $1 ORDER BY id")
        .bind(action)
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn allowed(pool: &PgPool, token: &str, permission: Permission) -> bool {
    match authz::check(pool, token, permission, "test", None, at(0))
        .await
        .unwrap()
    {
        Check::Allowed(_) => true,
        Check::Denied => false,
        Check::InvalidSession => panic!("expected a valid session"),
        Check::TwoFactorRequired => panic!("expected no two-step block"),
    }
}

#[test]
fn only_these_permissions_are_sensitive() {
    let sensitive: Vec<&str> = Permission::ALL
        .into_iter()
        .filter(|permission| permission.is_sensitive())
        .map(Permission::as_str)
        .collect();
    assert_eq!(
        sensitive,
        [
            "users.manage",
            "roles.manage",
            "security.manage",
            "settings.manage",
            "backups.manage",
            "modules.manage",
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn the_catalog_matches_the_schema(pool: PgPool) {
    setup(&pool).await;
    let unique: BTreeSet<&str> = Permission::ALL.iter().map(|p| p.as_str()).collect();
    assert_eq!(unique.len(), Permission::ALL.len());
    for permission in Permission::ALL {
        assert_eq!(Permission::parse(permission.as_str()), Some(permission));
        let valid: bool = sqlx::query_scalar("SELECT $1 ~ '^[a-z]+(\\.[a-z_]+)+$'")
            .bind(permission.as_str())
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(valid, "{}", permission.as_str());
    }
    assert_eq!(Permission::parse("items.delete_everything"), None);
    let seeded: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT permission FROM role_permissions")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(!seeded.is_empty());
    for permission in seeded {
        assert!(Permission::parse(&permission).is_some(), "{permission}");
    }
}

#[sqlx::test(migrations = false)]
async fn the_super_admin_can_do_everything(pool: PgPool) {
    setup(&pool).await;
    let (_, token) = with_role(&pool, "Ana Torres", "super_admin").await;
    for permission in Permission::ALL {
        assert!(allowed(&pool, &token, permission).await, "{permission:?}");
    }
    assert!(audit_details(&pool, "authz.denied").await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_custom_role_only_allows_its_permissions(pool: PgPool) {
    setup(&pool).await;
    let own = [
        Permission::ItemsDeposit,
        Permission::ItemsEditMetadata,
        Permission::StatsView,
    ];
    let role = custom(&pool, "Catalogador", &own).await;
    let carla = person(&pool, "Carla Ruiz", "staff").await;
    give(&pool, carla, role).await;
    let token = open_session(&pool, carla).await;

    for permission in Permission::ALL {
        assert_eq!(
            allowed(&pool, &token, permission).await,
            own.contains(&permission),
            "{permission:?}"
        );
    }
    let denied = audit_details(&pool, "authz.denied").await;
    assert_eq!(denied.len(), Permission::ALL.len() - own.len());
    assert!(
        denied
            .iter()
            .all(|details| details["reason"] == "missing_permission")
    );
}

#[sqlx::test(migrations = false)]
async fn an_account_without_roles_can_do_nothing(pool: PgPool) {
    setup(&pool).await;
    let nobody = person(&pool, "Sin Rol", "staff").await;
    let token = open_session(&pool, nobody).await;
    for permission in Permission::ALL {
        assert!(!allowed(&pool, &token, permission).await, "{permission:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn nobody_grants_permissions_they_do_not_have(pool: PgPool) {
    setup(&pool).await;
    let manager_role = custom(
        &pool,
        "Gestor",
        &[
            Permission::UsersManage,
            Permission::RolesManage,
            Permission::ItemsDeposit,
        ],
    )
    .await;
    let manager = person(&pool, "Luis Mora", "staff").await;
    give(&pool, manager, manager_role).await;
    let token = open_session(&pool, manager).await;
    let other = person(&pool, "Pedro Vega", "staff").await;

    let more = roles::create_role(
        &pool,
        &token,
        "Publicador",
        &[Permission::ItemsPublish],
        None,
        at(0),
    )
    .await
    .unwrap();
    assert_eq!(more, RoleOutcome::Denied);

    let RoleOutcome::Done(own) = roles::create_role(
        &pool,
        &token,
        "Solo depósito",
        &[Permission::ItemsDeposit],
        None,
        at(0),
    )
    .await
    .unwrap() else {
        panic!("expected a new role");
    };
    let widened = roles::update_role(
        &pool,
        &token,
        own,
        &[Permission::ItemsDeposit, Permission::ItemsPublish],
        None,
        at(0),
    )
    .await
    .unwrap();
    assert_eq!(widened, RoleOutcome::Denied);

    let reviewer = builtin(&pool, "reviewer").await;
    let assigned = roles::assign(&pool, &token, other, reviewer, None, at(0))
        .await
        .unwrap();
    assert_eq!(assigned, RoleOutcome::Denied);
    assert!(!has_role(&pool, other, reviewer).await);

    let depositor = builtin(&pool, "depositor").await;
    let assigned = roles::assign(&pool, &token, other, depositor, None, at(0))
        .await
        .unwrap();
    assert_eq!(assigned, RoleOutcome::Done(()));

    let held = custom(&pool, "Revisión", &[Permission::ItemsReview]).await;
    give(&pool, other, held).await;
    let removed = roles::unassign(&pool, &token, other, held, None, at(0))
        .await
        .unwrap();
    assert_eq!(removed, RoleOutcome::Denied);
    assert!(has_role(&pool, other, held).await);
    let deleted = roles::delete_role(&pool, &token, held, None, at(0))
        .await
        .unwrap();
    assert_eq!(deleted, RoleOutcome::Denied);

    let reasons: Vec<Value> = audit_details(&pool, "authz.denied")
        .await
        .into_iter()
        .map(|details| details["reason"].clone())
        .collect();
    assert_eq!(reasons.len(), 5);
    assert!(reasons.iter().all(|reason| reason == "grants_more"));
}

#[sqlx::test(migrations = false)]
async fn only_a_super_admin_grants_that_role_or_touches_one(pool: PgPool) {
    setup(&pool).await;
    let (ana, ana_token) = with_role(&pool, "Ana Torres", "super_admin").await;
    let (_, admin_token) = with_role(&pool, "Luis Mora", "admin").await;
    let pedro = person(&pool, "Pedro Vega", "staff").await;
    let super_admin = builtin(&pool, "super_admin").await;
    let depositor = builtin(&pool, "depositor").await;

    let outcomes = [
        roles::assign(&pool, &admin_token, pedro, super_admin, None, at(0))
            .await
            .unwrap(),
        roles::unassign(&pool, &admin_token, ana, super_admin, None, at(0))
            .await
            .unwrap(),
        roles::assign(&pool, &admin_token, ana, depositor, None, at(0))
            .await
            .unwrap(),
        roles::set_status(
            &pool,
            &admin_token,
            ana,
            AccountStatus::Disabled,
            None,
            at(0),
        )
        .await
        .unwrap(),
    ];
    assert!(
        outcomes
            .iter()
            .all(|outcome| *outcome == RoleOutcome::Denied)
    );
    let denied = audit_details(&pool, "authz.denied").await;
    assert_eq!(denied.len(), 4);
    assert!(
        denied
            .iter()
            .all(|details| details["reason"] == "super_admin_only")
    );
    assert!(!has_role(&pool, pedro, super_admin).await);
    assert!(has_role(&pool, ana, super_admin).await);

    let granted = roles::assign(&pool, &ana_token, pedro, super_admin, None, at(0))
        .await
        .unwrap();
    assert_eq!(granted, RoleOutcome::Done(()));
    assert_eq!(active_super_admins(&pool).await, 2);
}

#[sqlx::test(migrations = false)]
async fn the_last_active_super_admin_keeps_the_role(pool: PgPool) {
    setup(&pool).await;
    let (ana, ana_token) = with_role(&pool, "Ana Torres", "super_admin").await;
    let super_admin = builtin(&pool, "super_admin").await;

    let removed = roles::unassign(&pool, &ana_token, ana, super_admin, None, at(0))
        .await
        .unwrap();
    assert_eq!(removed, RoleOutcome::LastSuperAdmin);
    let disabled = roles::set_status(&pool, &ana_token, ana, AccountStatus::Disabled, None, at(0))
        .await
        .unwrap();
    assert_eq!(disabled, RoleOutcome::LastSuperAdmin);
    assert!(has_role(&pool, ana, super_admin).await);
    assert_eq!(active_super_admins(&pool).await, 1);

    let (luis, _) = with_role(&pool, "Luis Mora", "super_admin").await;
    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(luis)
        .execute(&pool)
        .await
        .unwrap();
    let removed = roles::unassign(&pool, &ana_token, ana, super_admin, None, at(0))
        .await
        .unwrap();
    assert_eq!(removed, RoleOutcome::LastSuperAdmin);
    assert!(has_role(&pool, ana, super_admin).await);

    let enabled = roles::set_status(&pool, &ana_token, luis, AccountStatus::Active, None, at(0))
        .await
        .unwrap();
    assert_eq!(enabled, RoleOutcome::Done(()));
    let removed = roles::unassign(&pool, &ana_token, ana, super_admin, None, at(0))
        .await
        .unwrap();
    assert_eq!(removed, RoleOutcome::Done(()));
    assert!(!has_role(&pool, ana, super_admin).await);
    assert_eq!(active_super_admins(&pool).await, 1);
    assert_eq!(audit_details(&pool, "role.unassign").await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn parallel_removals_leave_one_super_admin(pool: PgPool) {
    setup(&pool).await;
    let (ana, ana_token) = with_role(&pool, "Ana Torres", "super_admin").await;
    let (luis, luis_token) = with_role(&pool, "Luis Mora", "super_admin").await;
    let super_admin = builtin(&pool, "super_admin").await;

    let mut tasks = JoinSet::new();
    for n in 0..10 {
        let pool = pool.clone();
        let (token, target) = if n % 2 == 0 {
            (ana_token.clone(), luis)
        } else {
            (luis_token.clone(), ana)
        };
        tasks.spawn(async move {
            roles::unassign(&pool, &token, target, super_admin, None, at(0))
                .await
                .unwrap()
        });
    }
    let mut done = 0;
    while let Some(outcome) = tasks.join_next().await {
        match outcome.unwrap() {
            RoleOutcome::Done(()) => done += 1,
            RoleOutcome::LastSuperAdmin | RoleOutcome::Unchanged | RoleOutcome::Denied => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(done, 1);
    assert_eq!(active_super_admins(&pool).await, 1);
}

#[sqlx::test(migrations = false)]
async fn builtin_roles_cannot_be_changed_or_deleted(pool: PgPool) {
    setup(&pool).await;
    let (_, token) = with_role(&pool, "Ana Torres", "super_admin").await;
    for key in [
        "super_admin",
        "admin",
        "depositor",
        "reviewer",
        "metadata_editor",
    ] {
        let role = builtin(&pool, key).await;
        let updated = roles::update_role(
            &pool,
            &token,
            role,
            &[Permission::ItemsDeposit],
            None,
            at(0),
        )
        .await
        .unwrap();
        assert_eq!(updated, RoleOutcome::Builtin, "{key}");
        let deleted = roles::delete_role(&pool, &token, role, None, at(0))
            .await
            .unwrap();
        assert_eq!(deleted, RoleOutcome::Builtin, "{key}");
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM roles WHERE is_builtin")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 5);
}

#[sqlx::test(migrations = false)]
async fn a_role_in_use_cannot_be_deleted(pool: PgPool) {
    setup(&pool).await;
    let (_, token) = with_role(&pool, "Ana Torres", "super_admin").await;
    let carla = person(&pool, "Carla Ruiz", "staff").await;
    let RoleOutcome::Done(role) = roles::create_role(
        &pool,
        &token,
        "Catalogador",
        &[Permission::ItemsDeposit, Permission::StatsView],
        None,
        at(0),
    )
    .await
    .unwrap() else {
        panic!("expected a new role");
    };
    let assigned = roles::assign(&pool, &token, carla, role, None, at(0))
        .await
        .unwrap();
    assert_eq!(assigned, RoleOutcome::Done(()));
    let again = roles::assign(&pool, &token, carla, role, None, at(0))
        .await
        .unwrap();
    assert_eq!(again, RoleOutcome::Unchanged);

    let deleted = roles::delete_role(&pool, &token, role, None, at(0))
        .await
        .unwrap();
    assert_eq!(deleted, RoleOutcome::InUse);
    let removed = roles::unassign(&pool, &token, carla, role, None, at(0))
        .await
        .unwrap();
    assert_eq!(removed, RoleOutcome::Done(()));
    let deleted = roles::delete_role(&pool, &token, role, None, at(0))
        .await
        .unwrap();
    assert_eq!(deleted, RoleOutcome::Done(()));
    let gone = roles::delete_role(&pool, &token, role, None, at(0))
        .await
        .unwrap();
    assert_eq!(gone, RoleOutcome::NotFound);
}

#[sqlx::test(migrations = false)]
async fn role_names_are_checked(pool: PgPool) {
    setup(&pool).await;
    let (_, token) = with_role(&pool, "Ana Torres", "super_admin").await;
    let too_long = "a".repeat(roles::NAME_MAX_CHARS + 1);
    for name in ["", "   ", "Rol\u{7}", too_long.as_str()] {
        let outcome = roles::create_role(&pool, &token, name, &[], None, at(0))
            .await
            .unwrap();
        assert_eq!(outcome, RoleOutcome::InvalidName, "{name:?}");
    }
    let taken = roles::create_role(&pool, &token, "ADMINISTRADOR", &[], None, at(0))
        .await
        .unwrap();
    assert_eq!(taken, RoleOutcome::NameTaken);

    let RoleOutcome::Done(id) = roles::create_role(
        &pool,
        &token,
        "  Catalogador  ",
        &[Permission::ItemsDeposit],
        None,
        at(0),
    )
    .await
    .unwrap() else {
        panic!("expected a new role");
    };
    let (name, builtin): (String, bool) =
        sqlx::query_as("SELECT name, is_builtin FROM roles WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(name, "Catalogador");
    assert!(!builtin);
}

#[sqlx::test(migrations = false)]
async fn readers_do_not_get_roles(pool: PgPool) {
    setup(&pool).await;
    let (_, token) = with_role(&pool, "Ana Torres", "super_admin").await;
    let reader = person(&pool, "Lectora", "reader").await;
    let depositor = builtin(&pool, "depositor").await;
    let outcome = roles::assign(&pool, &token, reader, depositor, None, at(0))
        .await
        .unwrap();
    assert_eq!(outcome, RoleOutcome::NotStaff);
    let missing = roles::assign(&pool, &token, Uuid::nil(), depositor, None, at(0))
        .await
        .unwrap();
    assert_eq!(missing, RoleOutcome::NotFound);
}

#[sqlx::test(migrations = false)]
async fn disabling_closes_every_session(pool: PgPool) {
    setup(&pool).await;
    let (_, token) = with_role(&pool, "Ana Torres", "super_admin").await;
    let (carla, first) = with_role(&pool, "Carla Ruiz", "depositor").await;
    let second = open_session(&pool, carla).await;

    let disabled = roles::set_status(&pool, &token, carla, AccountStatus::Disabled, None, at(0))
        .await
        .unwrap();
    assert_eq!(disabled, RoleOutcome::Done(()));
    for text in [&first, &second] {
        assert!(session::check(&pool, text, at(0)).await.unwrap().is_none());
    }
    let reasons: Vec<Option<String>> =
        sqlx::query_scalar("SELECT revoke_reason FROM sessions WHERE user_id = $1")
            .bind(carla)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(reasons, vec![Some("disabled".to_string()); 2]);
    let details = audit_details(&pool, "user.disable").await;
    assert_eq!(details.len(), 1);
    assert_eq!(details[0]["sessions_closed"], 2);

    let again = roles::set_status(&pool, &token, carla, AccountStatus::Disabled, None, at(0))
        .await
        .unwrap();
    assert_eq!(again, RoleOutcome::Unchanged);
    let enabled = roles::set_status(&pool, &token, carla, AccountStatus::Active, None, at(0))
        .await
        .unwrap();
    assert_eq!(enabled, RoleOutcome::Done(()));
    assert_eq!(audit_details(&pool, "user.enable").await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn an_invalid_session_changes_nothing(pool: PgPool) {
    setup(&pool).await;
    let carla = person(&pool, "Carla Ruiz", "staff").await;
    let depositor = builtin(&pool, "depositor").await;
    let outcome = roles::assign(&pool, "no-es-un-token", carla, depositor, None, at(0))
        .await
        .unwrap();
    assert_eq!(outcome, RoleOutcome::InvalidSession);
    let check = authz::check(&pool, "", Permission::ItemsDeposit, "test", None, at(0))
        .await
        .unwrap();
    assert_eq!(check, Check::InvalidSession);
    assert!(!has_role(&pool, carla, depositor).await);
}

#[sqlx::test(migrations = false)]
async fn a_closed_database_denies(pool: PgPool) {
    setup(&pool).await;
    let (_, token) = with_role(&pool, "Ana Torres", "super_admin").await;
    let carla = person(&pool, "Carla Ruiz", "staff").await;
    let depositor = builtin(&pool, "depositor").await;
    pool.close().await;
    let check = authz::check(&pool, &token, Permission::ItemsDeposit, "test", None, at(0)).await;
    assert!(check.is_err());
    let outcome = roles::assign(&pool, &token, carla, depositor, None, at(0)).await;
    assert!(outcome.is_err());
}

#[sqlx::test(migrations = false)]
async fn every_change_is_audited_without_secrets(pool: PgPool) {
    setup(&pool).await;
    let (ana, token) = with_role(&pool, "Ana Torres", "super_admin").await;
    let carla = person(&pool, "Carla Ruiz", "staff").await;
    let RoleOutcome::Done(role) = roles::create_role(
        &pool,
        &token,
        "Catalogador",
        &[Permission::ItemsDeposit],
        None,
        at(0),
    )
    .await
    .unwrap() else {
        panic!("expected a new role");
    };
    let steps = [
        roles::update_role(
            &pool,
            &token,
            role,
            &[Permission::ItemsDeposit, Permission::StatsView],
            None,
            at(0),
        )
        .await
        .unwrap(),
        roles::assign(&pool, &token, carla, role, None, at(0))
            .await
            .unwrap(),
        roles::unassign(&pool, &token, carla, role, None, at(0))
            .await
            .unwrap(),
        roles::delete_role(&pool, &token, role, None, at(0))
            .await
            .unwrap(),
        roles::set_status(&pool, &token, carla, AccountStatus::Disabled, None, at(0))
            .await
            .unwrap(),
        roles::set_status(&pool, &token, carla, AccountStatus::Active, None, at(0))
            .await
            .unwrap(),
    ];
    assert!(steps.iter().all(|step| *step == RoleOutcome::Done(())));

    for action in [
        "role.create",
        "role.update",
        "role.assign",
        "role.unassign",
        "role.delete",
        "user.disable",
        "user.enable",
    ] {
        let rows: Vec<(String, Option<Uuid>)> =
            sqlx::query_as("SELECT actor_kind, actor_id FROM audit_log WHERE action = $1")
                .bind(action)
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(rows, vec![("user".to_string(), Some(ana))], "{action}");
    }
    let update = audit_details(&pool, "role.update").await;
    assert_eq!(update[0]["added"], serde_json::json!(["stats.view"]));
    assert_eq!(update[0]["removed"], serde_json::json!([]));
    let everything: Vec<String> = sqlx::query_scalar("SELECT a::text FROM audit_log a")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(everything.iter().all(|row| !row.contains(&token)));
}
