// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::net::{IpAddr, Ipv4Addr};

use ateneo_core::auth::hashing;
use ateneo_core::auth::keys::EncryptionKey;
use ateneo_core::auth::login::{self, LoginOutcome};
use ateneo_core::auth::password::Password;
use ateneo_core::auth::session::Client;
use sqlx::PgPool;
use sqlx::types::time::OffsetDateTime;

const PASSWORD: &str = "nubes moradas sobre quito";
const WRONG: &str = "esta no es la clave correcta";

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

#[sqlx::test(migrations = false)]
async fn every_failure_computes_exactly_one_argon2id(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    account(&pool, "sin-clave@ejemplo.edu", None, "staff", "active").await;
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
    account(
        &pool,
        "persona@ejemplo.edu",
        Some(PASSWORD),
        "staff",
        "active",
    )
    .await;

    let key = EncryptionKey::new(1, [7u8; 32]).login_email_key();
    let client = Client {
        ip: Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))),
        user_agent: None,
    };
    let now = OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap();
    let cases = [
        ("nadie@ejemplo.edu", PASSWORD),
        ("sin-clave@ejemplo.edu", PASSWORD),
        ("apagada@ejemplo.edu", PASSWORD),
        ("lector@ejemplo.edu", PASSWORD),
        ("persona@ejemplo.edu", WRONG),
    ];
    for (email, password) in cases {
        let password = Password::new(password);
        let before = hashing::started_hashes();
        let outcome = login::login(&pool, &key, email, &password, client, now)
            .await
            .unwrap();
        assert!(
            matches!(outcome, LoginOutcome::Failure),
            "{email}: {outcome:?}"
        );
        assert_eq!(hashing::started_hashes() - before, 1, "{email}");
    }
}
