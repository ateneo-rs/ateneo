// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::time::Duration;

use ateneo_core::auth::authz::{self, Check};
use ateneo_core::auth::keys::EncryptionKey;
use ateneo_core::auth::mfa::{self, GRACE_DAYS, State, Summary};
use ateneo_core::auth::permission::Permission;
use ateneo_core::auth::roles::{self, RoleOutcome};
use ateneo_core::auth::session::{self, Client};
use ateneo_core::auth::totp::{self, Algorithm, DIGITS, STEP_SECONDS, TotpSeed};
use ateneo_core::auth::two_factor::{self, TwoFactorOutcome};
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

fn at(seconds: u64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap() + Duration::from_secs(seconds)
}

fn key() -> EncryptionKey {
    EncryptionKey::new(1, [7u8; 32])
}

fn code(seed: &TotpSeed, now: OffsetDateTime) -> String {
    let value = totp::totp(
        Algorithm::Sha1,
        seed.as_bytes(),
        now.unix_timestamp(),
        STEP_SECONDS,
        DIGITS,
    )
    .unwrap();
    totp::format_code(value, DIGITS).unwrap()
}

async fn setup(pool: &PgPool) {
    ateneo_core::db::migrate(pool).await.unwrap();
}

async fn person(pool: &PgPool, name: &str) -> Uuid {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (kind, display_name) VALUES ('staff', $1) RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    let email = format!("{}@ejemplo.edu", id.simple());
    sqlx::query("INSERT INTO user_emails (user_id, email, is_primary) VALUES ($1, $2, true)")
        .bind(id)
        .bind(email)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn builtin(pool: &PgPool, key: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM roles WHERE key = $1")
        .bind(key)
        .fetch_one(pool)
        .await
        .unwrap()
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

async fn give(pool: &PgPool, user_id: Uuid, role_id: Uuid) {
    sqlx::query("INSERT INTO role_assignments (user_id, role_id) VALUES ($1, $2)")
        .bind(user_id)
        .bind(role_id)
        .execute(pool)
        .await
        .unwrap();
}

async fn open_session(pool: &PgPool, user_id: Uuid, now: OffsetDateTime) -> String {
    let mut tx = pool.begin().await.unwrap();
    let new = session::create(&mut tx, user_id, false, Client::default(), now)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    new.token.to_text().to_string()
}

async fn super_admin(pool: &PgPool) -> Uuid {
    let ana = person(pool, "Ana Torres").await;
    give(pool, ana, builtin(pool, "super_admin").await).await;
    ana
}

async fn check(pool: &PgPool, user_id: Uuid, now: OffsetDateTime) -> Check {
    let token = open_session(pool, user_id, now).await;
    authz::check(pool, &token, Permission::UsersManage, "test", None, now)
        .await
        .unwrap()
}

async fn check_modules(pool: &PgPool, user_id: Uuid, now: OffsetDateTime) -> Check {
    let token = open_session(pool, user_id, now).await;
    authz::check(pool, &token, Permission::ModulesManage, "test", None, now)
        .await
        .unwrap()
}

fn allowed(check: &Check) -> bool {
    matches!(check, Check::Allowed(_))
}

async fn state(pool: &PgPool, user_id: Uuid, now: OffsetDateTime) -> State {
    let mut conn = pool.acquire().await.unwrap();
    let principal = authz::load(&mut conn, user_id).await.unwrap().unwrap();
    mfa::state(&mut conn, &principal, now).await.unwrap()
}

async fn since(pool: &PgPool, user_id: Uuid) -> Option<OffsetDateTime> {
    sqlx::query_scalar("SELECT mfa_required_since FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn set_since(pool: &PgPool, user_id: Uuid, value: OffsetDateTime) {
    sqlx::query("UPDATE users SET mfa_required_since = $2 WHERE id = $1")
        .bind(user_id)
        .bind(value)
        .execute(pool)
        .await
        .unwrap();
}

async fn denied_reasons(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT details->>'reason' FROM audit_log WHERE action = 'authz.denied' ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn begin(pool: &PgPool, token: &str, now: OffsetDateTime) -> TotpSeed {
    let TwoFactorOutcome::Done(seed) = two_factor::begin(pool, &key(), token, now).await.unwrap()
    else {
        panic!("expected a pending seed");
    };
    seed
}

async fn enable(pool: &PgPool, user_id: Uuid, now: OffsetDateTime) -> TotpSeed {
    let token = open_session(pool, user_id, now).await;
    let seed = begin(pool, &token, now).await;
    let confirmed = two_factor::confirm(pool, &key(), &token, &code(&seed, now), None, now)
        .await
        .unwrap();
    assert!(matches!(confirmed, TwoFactorOutcome::Done(_)));
    seed
}

#[sqlx::test(migrations = false)]
async fn a_sensitive_role_starts_the_grace(pool: PgPool) {
    setup(&pool).await;
    let ana = super_admin(&pool).await;
    let ana_token = open_session(&pool, ana, at(HOUR)).await;
    let carla = person(&pool, "Carla Ruiz").await;
    let pedro = person(&pool, "Pedro Vega").await;
    let luis = person(&pool, "Luis Mora").await;

    for (user, key) in [
        (carla, "admin"),
        (pedro, "super_admin"),
        (luis, "depositor"),
    ] {
        let role = builtin(&pool, key).await;
        let outcome = roles::assign(&pool, &ana_token, user, role, None, at(HOUR))
            .await
            .unwrap();
        assert_eq!(outcome, RoleOutcome::Done(()), "{key}");
    }
    assert_eq!(since(&pool, carla).await, Some(at(HOUR)));
    assert_eq!(since(&pool, pedro).await, Some(at(HOUR)));
    assert_eq!(since(&pool, luis).await, None);
}

#[sqlx::test(migrations = false)]
async fn widening_a_role_starts_the_grace_for_every_holder(pool: PgPool) {
    setup(&pool).await;
    let ana = super_admin(&pool).await;
    let ana_token = open_session(&pool, ana, at(HOUR)).await;
    let role = custom(&pool, "Catalogador", &[Permission::ItemsDeposit]).await;
    let carla = person(&pool, "Carla Ruiz").await;
    let pedro = person(&pool, "Pedro Vega").await;
    give(&pool, carla, role).await;
    give(&pool, pedro, role).await;

    let outcome = roles::update_role(
        &pool,
        &ana_token,
        role,
        &[Permission::ItemsDeposit, Permission::UsersManage],
        None,
        at(HOUR),
    )
    .await
    .unwrap();
    assert_eq!(outcome, RoleOutcome::Done(()));
    assert_eq!(since(&pool, carla).await, Some(at(HOUR)));
    assert_eq!(since(&pool, pedro).await, Some(at(HOUR)));
}

#[sqlx::test(migrations = false)]
async fn a_second_sensitive_role_keeps_the_date(pool: PgPool) {
    setup(&pool).await;
    let ana = super_admin(&pool).await;
    let carla = person(&pool, "Carla Ruiz").await;
    let first = open_session(&pool, ana, at(0)).await;
    let admin = builtin(&pool, "admin").await;
    roles::assign(&pool, &first, carla, admin, None, at(0))
        .await
        .unwrap();

    let security = custom(&pool, "Seguridad", &[Permission::SecurityManage]).await;
    let later = open_session(&pool, ana, at(DAY)).await;
    let outcome = roles::assign(&pool, &later, carla, security, None, at(DAY))
        .await
        .unwrap();
    assert_eq!(outcome, RoleOutcome::Done(()));
    assert_eq!(since(&pool, carla).await, Some(at(0)));
}

#[sqlx::test(migrations = false)]
async fn managing_modules_requires_two_step_verification(pool: PgPool) {
    setup(&pool).await;
    let ana = super_admin(&pool).await;
    let ana_token = open_session(&pool, ana, at(0)).await;
    let carla = person(&pool, "Carla Ruiz").await;
    let modules = custom(&pool, "Módulos", &[Permission::ModulesManage]).await;
    let outcome = roles::assign(&pool, &ana_token, carla, modules, None, at(0))
        .await
        .unwrap();
    assert_eq!(outcome, RoleOutcome::Done(()));
    assert_eq!(since(&pool, carla).await, Some(at(0)));

    assert!(allowed(&check_modules(&pool, carla, at(7 * DAY - 1)).await));
    assert_eq!(
        check_modules(&pool, carla, at(7 * DAY)).await,
        Check::TwoFactorRequired
    );
    enable(&pool, carla, at(7 * DAY)).await;
    assert!(allowed(&check_modules(&pool, carla, at(7 * DAY)).await));
}

#[sqlx::test(migrations = false)]
async fn an_account_that_already_managed_modules_gets_the_full_grace(pool: PgPool) {
    setup(&pool).await;
    let carla = person(&pool, "Carla Ruiz").await;
    let modules = custom(&pool, "Módulos", &[Permission::ModulesManage]).await;
    give(&pool, carla, modules).await;
    assert_eq!(since(&pool, carla).await, None);

    assert!(allowed(&check_modules(&pool, carla, at(30 * DAY)).await));
    assert_eq!(since(&pool, carla).await, Some(at(30 * DAY)));
    assert_eq!(
        state(&pool, carla, at(30 * DAY)).await,
        State::Grace {
            days_left: GRACE_DAYS
        }
    );
}

#[sqlx::test(migrations = false)]
async fn the_grace_counts_down_and_then_blocks(pool: PgPool) {
    setup(&pool).await;
    let ana = super_admin(&pool).await;
    let ana_token = open_session(&pool, ana, at(0)).await;
    let carla = person(&pool, "Carla Ruiz").await;
    let admin = builtin(&pool, "admin").await;
    roles::assign(&pool, &ana_token, carla, admin, None, at(0))
        .await
        .unwrap();

    assert_eq!(
        state(&pool, carla, at(0)).await,
        State::Grace {
            days_left: GRACE_DAYS
        }
    );
    assert_eq!(
        state(&pool, carla, at(DAY + HOUR)).await,
        State::Grace { days_left: 6 }
    );
    assert_eq!(
        state(&pool, carla, at(6 * DAY)).await,
        State::Grace { days_left: 1 }
    );
    assert_eq!(
        state(&pool, carla, at(7 * DAY - 1)).await,
        State::Grace { days_left: 1 }
    );
    assert!(allowed(&check(&pool, carla, at(7 * DAY - 1)).await));
    assert_eq!(state(&pool, carla, at(7 * DAY)).await, State::Overdue);

    let blocked = at(7 * DAY);
    assert_eq!(check(&pool, carla, blocked).await, Check::TwoFactorRequired);
    let token = open_session(&pool, carla, blocked).await;
    let depositor = builtin(&pool, "depositor").await;
    let outcome = roles::assign(&pool, &token, ana, depositor, None, blocked)
        .await
        .unwrap();
    assert_eq!(outcome, RoleOutcome::TwoFactorRequired);
    assert_eq!(
        denied_reasons(&pool).await,
        vec!["two_factor_required", "two_factor_required"]
    );
    assert!(session::logout(&pool, &token, None, blocked).await.unwrap());
}

#[sqlx::test(migrations = false)]
async fn begin_without_confirm_does_not_unblock(pool: PgPool) {
    setup(&pool).await;
    let carla = person(&pool, "Carla Ruiz").await;
    give(&pool, carla, builtin(&pool, "admin").await).await;
    set_since(&pool, carla, at(0)).await;

    let blocked = at(8 * DAY);
    let token = open_session(&pool, carla, blocked).await;
    let seed = begin(&pool, &token, blocked).await;
    let pending: bool =
        sqlx::query_scalar("SELECT confirmed_at IS NULL FROM user_totp WHERE user_id = $1")
            .bind(carla)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(pending);
    assert_eq!(state(&pool, carla, blocked).await, State::Overdue);
    assert_eq!(check(&pool, carla, blocked).await, Check::TwoFactorRequired);

    let confirmed =
        two_factor::confirm(&pool, &key(), &token, &code(&seed, blocked), None, blocked)
            .await
            .unwrap();
    assert!(matches!(confirmed, TwoFactorOutcome::Done(_)));
    assert_eq!(state(&pool, carla, blocked).await, State::Enabled);
    assert!(allowed(&check(&pool, carla, blocked).await));
}

#[sqlx::test(migrations = false)]
async fn turning_it_off_after_the_grace_blocks_at_once(pool: PgPool) {
    setup(&pool).await;
    let carla = person(&pool, "Carla Ruiz").await;
    give(&pool, carla, builtin(&pool, "admin").await).await;
    set_since(&pool, carla, at(0)).await;
    let seed = enable(&pool, carla, at(DAY)).await;

    let later = at(10 * DAY);
    assert!(allowed(&check(&pool, carla, later).await));
    let token = open_session(&pool, carla, later).await;
    let disabled = two_factor::disable(&pool, &key(), &token, &code(&seed, later), None, later)
        .await
        .unwrap();
    assert!(matches!(disabled, TwoFactorOutcome::Done(())));
    assert_eq!(since(&pool, carla).await, Some(at(0)));
    assert_eq!(check(&pool, carla, later).await, Check::TwoFactorRequired);
}

#[sqlx::test(migrations = false)]
async fn losing_the_permission_clears_the_date(pool: PgPool) {
    setup(&pool).await;
    let ana = super_admin(&pool).await;
    let carla = person(&pool, "Carla Ruiz").await;
    let pedro = person(&pool, "Pedro Vega").await;
    let admin = builtin(&pool, "admin").await;
    let managers = custom(&pool, "Gestión", &[Permission::UsersManage]).await;
    let first = open_session(&pool, ana, at(0)).await;
    roles::assign(&pool, &first, carla, admin, None, at(0))
        .await
        .unwrap();
    roles::assign(&pool, &first, pedro, managers, None, at(0))
        .await
        .unwrap();
    enable(&pool, carla, at(HOUR)).await;

    let later = open_session(&pool, ana, at(DAY)).await;
    let removed = roles::unassign(&pool, &later, carla, admin, None, at(DAY))
        .await
        .unwrap();
    assert_eq!(removed, RoleOutcome::Done(()));
    assert_eq!(since(&pool, carla).await, None);
    let confirmed: bool =
        sqlx::query_scalar("SELECT confirmed_at IS NOT NULL FROM user_totp WHERE user_id = $1")
            .bind(carla)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(confirmed);

    let narrowed = roles::update_role(
        &pool,
        &later,
        managers,
        &[Permission::ItemsDeposit],
        None,
        at(DAY),
    )
    .await
    .unwrap();
    assert_eq!(narrowed, RoleOutcome::Done(()));
    assert_eq!(since(&pool, pedro).await, None);
}

#[sqlx::test(migrations = false)]
async fn accounts_without_sensitive_permissions_are_never_blocked(pool: PgPool) {
    setup(&pool).await;
    let carla = person(&pool, "Carla Ruiz").await;
    give(&pool, carla, builtin(&pool, "depositor").await).await;
    let token = open_session(&pool, carla, at(30 * DAY)).await;
    let outcome = authz::check(
        &pool,
        &token,
        Permission::ItemsDeposit,
        "test",
        None,
        at(30 * DAY),
    )
    .await
    .unwrap();
    assert!(allowed(&outcome));
    assert_eq!(state(&pool, carla, at(30 * DAY)).await, State::NotRequired);
    assert_eq!(since(&pool, carla).await, None);
}

#[sqlx::test(migrations = false)]
async fn a_role_given_by_sql_starts_the_grace_on_first_access(pool: PgPool) {
    setup(&pool).await;
    let carla = person(&pool, "Carla Ruiz").await;
    give(&pool, carla, builtin(&pool, "admin").await).await;
    assert_eq!(since(&pool, carla).await, None);

    assert!(allowed(&check(&pool, carla, at(DAY)).await));
    assert_eq!(since(&pool, carla).await, Some(at(DAY)));
    assert!(allowed(&check(&pool, carla, at(8 * DAY - 1)).await));
    assert_eq!(
        check(&pool, carla, at(8 * DAY)).await,
        Check::TwoFactorRequired
    );
    assert_eq!(since(&pool, carla).await, Some(at(DAY)));
}

#[sqlx::test(migrations = false)]
async fn a_date_in_the_future_goes_back_to_now(pool: PgPool) {
    setup(&pool).await;
    let carla = person(&pool, "Carla Ruiz").await;
    give(&pool, carla, builtin(&pool, "admin").await).await;
    set_since(&pool, carla, at(30 * DAY)).await;

    assert_eq!(
        state(&pool, carla, at(0)).await,
        State::Grace {
            days_left: GRACE_DAYS
        }
    );
    assert!(allowed(&check(&pool, carla, at(0)).await));
    assert_eq!(since(&pool, carla).await, Some(at(0)));
    assert_eq!(
        state(&pool, carla, at(0)).await,
        State::Grace {
            days_left: GRACE_DAYS
        }
    );
    assert_eq!(
        check(&pool, carla, at(7 * DAY)).await,
        Check::TwoFactorRequired
    );
}

#[sqlx::test(migrations = false)]
async fn required_accounts_lists_each_state_and_counts_them(pool: PgPool) {
    setup(&pool).await;
    let ana = super_admin(&pool).await;
    enable(&pool, ana, at(0)).await;
    let admin = builtin(&pool, "admin").await;
    let carla = person(&pool, "Carla Ruiz").await;
    give(&pool, carla, admin).await;
    set_since(&pool, carla, at(5 * DAY)).await;
    let pedro = person(&pool, "Pedro Vega").await;
    give(&pool, pedro, admin).await;
    set_since(&pool, pedro, at(0)).await;
    let luis = person(&pool, "Luis Mora").await;
    give(&pool, luis, admin).await;
    sqlx::query("DELETE FROM user_emails WHERE user_id = $1")
        .bind(luis)
        .execute(&pool)
        .await
        .unwrap();
    let eva = person(&pool, "Eva Soto").await;
    give(&pool, eva, builtin(&pool, "depositor").await).await;
    let rosa = person(&pool, "Rosa Gil").await;
    give(&pool, rosa, admin).await;
    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(rosa)
        .execute(&pool)
        .await
        .unwrap();

    let accounts = mfa::required_accounts(&pool, at(8 * DAY)).await.unwrap();

    let mut found: Vec<(Uuid, bool, State)> = accounts
        .iter()
        .map(|account| (account.user_id, account.super_admin, account.state))
        .collect();
    found.sort_by_key(|(id, _, _)| *id);
    let mut expected = vec![
        (ana, true, State::Enabled),
        (carla, false, State::Grace { days_left: 4 }),
        (pedro, false, State::Overdue),
        (
            luis,
            false,
            State::Grace {
                days_left: GRACE_DAYS,
            },
        ),
    ];
    expected.sort_by_key(|(id, _, _)| *id);
    assert_eq!(found, expected);
    assert_eq!(accounts.last().map(|account| account.user_id), Some(luis));
    assert!(
        accounts
            .iter()
            .all(|account| { (account.user_id == luis) == account.email.is_none() })
    );
    assert_eq!(since(&pool, luis).await, None);
    assert_eq!(
        mfa::summary(&accounts),
        Summary {
            required: 4,
            enabled: 1,
            grace: 2,
            overdue: 1,
        }
    );
}
