// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::net::{IpAddr, Ipv4Addr};

use ateneo_core::auth::hashing;
use ateneo_core::auth::keys::{EncryptionKey, LoginEmailKey};
use ateneo_core::auth::login::{self, LoginOutcome, ReauthOutcome};
use ateneo_core::auth::password::Password;
use ateneo_core::auth::policy;
use ateneo_core::auth::session::Client;
use sqlx::PgPool;
use sqlx::types::time::OffsetDateTime;

const PASSWORD: &str = "nubes moradas sobre quito";
const WRONG: &str = "esta no es la clave correcta";
const EMAIL: &str = "persona@ejemplo.edu";

fn overlong() -> String {
    "a".repeat(1024 * 1024)
}

fn key() -> LoginEmailKey {
    EncryptionKey::new(1, [7u8; 32]).login_email_key()
}

fn client(last: u8) -> Client<'static> {
    Client {
        ip: Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, last))),
        user_agent: None,
    }
}

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap()
}

async fn account(pool: &PgPool, email: &str, password: Option<&str>, kind: &str, status: &str) {
    let hash = match password {
        Some(password) => Some(hashing::hash(password).await.unwrap()),
        None => None,
    };
    sqlx::query(
        "WITH created AS ( \
             INSERT INTO users (kind, display_name, status, password_hash, disabled_at) \
             VALUES ($1, 'Persona de prueba', $2, $3, CASE WHEN $2 = 'disabled' THEN now() END) \
             RETURNING id \
         ) \
         INSERT INTO user_emails (user_id, email, is_primary) SELECT id, $4, true FROM created",
    )
    .bind(kind)
    .bind(status)
    .bind(hash)
    .bind(email)
    .execute(pool)
    .await
    .unwrap();
}

async fn last_reason(pool: &PgPool) -> (bool, Option<String>) {
    sqlx::query_as("SELECT success, reason FROM login_attempts ORDER BY id DESC LIMIT 1")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn login_once(pool: &PgPool, email: &str, password: &str, last: u8) -> (LoginOutcome, usize) {
    let password = Password::new(password);
    let before = hashing::started_hashes();
    let outcome = login::login(pool, &key(), email, &password, client(last), now())
        .await
        .unwrap();
    (outcome, hashing::started_hashes() - before)
}

#[sqlx::test(migrations = false)]
async fn overlong_passwords_fail_like_wrong_ones_with_one_argon2id(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    account(&pool, EMAIL, Some(PASSWORD), "staff", "active").await;
    account(
        &pool,
        "apagada@ejemplo.edu",
        Some(PASSWORD),
        "staff",
        "disabled",
    )
    .await;
    account(
        &pool,
        "lector@ejemplo.edu",
        Some(PASSWORD),
        "reader",
        "active",
    )
    .await;
    account(&pool, "sin-clave@ejemplo.edu", None, "staff", "active").await;

    let long = overlong();
    assert!(policy::too_long(&long));

    let (wrong, wrong_hashes) = login_once(&pool, EMAIL, WRONG, 1).await;
    assert!(matches!(wrong, LoginOutcome::Failure), "{wrong:?}");
    assert_eq!(wrong_hashes, 1);
    assert_eq!(
        last_reason(&pool).await,
        (false, Some("bad_password".into()))
    );

    let cases = [
        (EMAIL, "bad_password"),
        ("nadie@ejemplo.edu", "unknown_email"),
        ("apagada@ejemplo.edu", "bad_password"),
        ("lector@ejemplo.edu", "not_staff"),
        ("sin-clave@ejemplo.edu", "no_password"),
    ];
    for (email, reason) in cases {
        let (outcome, hashes) = login_once(&pool, email, &long, 2).await;
        assert!(
            matches!(outcome, LoginOutcome::Failure),
            "{email}: {outcome:?}"
        );
        assert_eq!(hashes, 1, "{email}");
        assert_eq!(
            last_reason(&pool).await,
            (false, Some(reason.into())),
            "{email}"
        );
    }

    let (correct, _) = login_once(&pool, EMAIL, PASSWORD, 3).await;
    let LoginOutcome::Success(session) = correct else {
        panic!("{correct:?}");
    };
    let token = session.token.to_text();

    let password = Password::new(WRONG);
    let before = hashing::started_hashes();
    let wrong = login::reauthenticate(&pool, &key(), &token, &password, client(3), now())
        .await
        .unwrap();
    assert!(matches!(wrong, ReauthOutcome::Failure), "{wrong:?}");
    assert_eq!(hashing::started_hashes() - before, 1);
    assert_eq!(
        last_reason(&pool).await,
        (false, Some("bad_password".into()))
    );

    let password = Password::new(long.as_str());
    let before = hashing::started_hashes();
    let outcome = login::reauthenticate(&pool, &key(), &token, &password, client(3), now())
        .await
        .unwrap();
    assert!(matches!(outcome, ReauthOutcome::Failure), "{outcome:?}");
    assert_eq!(hashing::started_hashes() - before, 1);
    assert_eq!(
        last_reason(&pool).await,
        (false, Some("bad_password".into()))
    );

    for _ in 0..5 {
        let (outcome, _) = login_once(&pool, EMAIL, &long, 4).await;
        assert!(matches!(outcome, LoginOutcome::Failure), "{outcome:?}");
    }
    let (outcome, hashes) = login_once(&pool, EMAIL, PASSWORD, 4).await;
    assert!(
        matches!(outcome, LoginOutcome::Throttled { .. }),
        "{outcome:?}"
    );
    assert_eq!(hashes, 0);
}
