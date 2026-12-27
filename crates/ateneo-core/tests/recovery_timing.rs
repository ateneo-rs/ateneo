// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use ateneo_core::auth::hashing;
use ateneo_core::auth::keys::EncryptionKey;
use ateneo_core::auth::login::{self, LoginOutcome, SecondStepOutcome};
use ateneo_core::auth::password::Password;
use ateneo_core::auth::recovery::RecoveryCode;
use ateneo_core::auth::session::Client;
use ateneo_core::auth::totp::{self, Algorithm, DIGITS, STEP_SECONDS};
use ateneo_core::auth::two_factor::{self, TwoFactorOutcome};
use sqlx::PgPool;
use sqlx::types::time::OffsetDateTime;

const PASSWORD: &str = "nubes moradas sobre quito";
const EMAIL: &str = "persona@ejemplo.edu";

fn key() -> EncryptionKey {
    EncryptionKey::new(1, [7u8; 32])
}

fn at(seconds: u64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap() + Duration::from_secs(seconds)
}

fn client(n: u8) -> Client<'static> {
    Client {
        ip: Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, n))),
        user_agent: None,
    }
}

fn text(letter: char, digits: &str) -> String {
    format!("{letter}-{}-{}", &digits[..4], &digits[4..])
}

fn other_digits(digits: &str) -> String {
    let value: u32 = digits.parse().unwrap();
    format!("{:08}", (value + 1) % 100_000_000)
}

async fn login(pool: &PgPool, n: u8, now: OffsetDateTime) -> LoginOutcome {
    login::login(
        pool,
        &key().login_email_key(),
        EMAIL,
        &Password::new(PASSWORD),
        client(n),
        now,
    )
    .await
    .unwrap()
}

async fn second_step(pool: &PgPool, n: u8, code: &str) -> (SecondStepOutcome, usize) {
    let outcome = login(pool, n, at(60)).await;
    let LoginOutcome::SecondFactorRequired { challenge } = outcome else {
        panic!("{outcome:?}");
    };
    let before = hashing::started_hashes();
    let outcome =
        login::login_second_step(pool, &key(), &challenge.to_text(), code, client(n), at(60))
            .await
            .unwrap();
    (outcome, hashing::started_hashes() - before)
}

#[sqlx::test(migrations = false)]
async fn every_recovery_code_attempt_computes_exactly_one_argon2id(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    let hash = hashing::hash(PASSWORD).await.unwrap();
    sqlx::query(
        "WITH created AS ( \
             INSERT INTO users (kind, display_name, status, password_hash) \
             VALUES ('staff', 'Persona de prueba', 'active', $1) RETURNING id \
         ) \
         INSERT INTO user_emails (user_id, email, is_primary) SELECT id, $2, true FROM created",
    )
    .bind(hash)
    .bind(EMAIL)
    .execute(&pool)
    .await
    .unwrap();

    let LoginOutcome::Success(session) = login(&pool, 1, at(0)).await else {
        panic!("login failed");
    };
    let token = session.token.to_text();
    let TwoFactorOutcome::Done(seed) = two_factor::begin(&pool, &key(), &token, at(0))
        .await
        .unwrap()
    else {
        panic!("begin failed");
    };
    let code = totp::totp(
        Algorithm::Sha1,
        seed.as_bytes(),
        at(0).unix_timestamp(),
        STEP_SECONDS,
        DIGITS,
    )
    .unwrap();
    let code = totp::format_code(code, DIGITS).unwrap();
    let TwoFactorOutcome::Done(codes) =
        two_factor::confirm(&pool, &key(), &token, &code, None, at(0))
            .await
            .unwrap()
    else {
        panic!("confirm failed");
    };
    let codes: Vec<(char, String)> = codes
        .iter()
        .map(|code: &RecoveryCode| (code.letter(), code.digits().to_string()))
        .collect();

    let (correct, hashes) = second_step(&pool, 2, &text(codes[0].0, &codes[0].1)).await;
    assert!(
        matches!(correct, SecondStepOutcome::Success(_)),
        "{correct:?}"
    );
    assert_eq!(hashes, 1);

    sqlx::query("DELETE FROM user_recovery_codes WHERE slot = 9")
        .execute(&pool)
        .await
        .unwrap();

    let cases = [
        ("wrong letter", text(codes[2].0, &codes[1].1)),
        ("used letter", text(codes[0].0, &codes[0].1)),
        ("missing row", text(codes[9].0, &codes[9].1)),
        ("wrong number", text(codes[3].0, &other_digits(&codes[3].1))),
    ];
    for (index, (name, input)) in cases.iter().enumerate() {
        let n = u8::try_from(index).unwrap() + 3;
        let (outcome, hashes) = second_step(&pool, n, input).await;
        assert!(
            matches!(outcome, SecondStepOutcome::Failure),
            "{name}: {outcome:?}"
        );
        assert_eq!(hashes, 1, "{name}");
    }

    let window: Vec<String> = [30u64, 60, 90]
        .iter()
        .map(|seconds| {
            let value = totp::totp(
                Algorithm::Sha1,
                seed.as_bytes(),
                at(*seconds).unix_timestamp(),
                STEP_SECONDS,
                DIGITS,
            )
            .unwrap();
            totp::format_code(value, DIGITS).unwrap()
        })
        .collect();
    let wrong_totp = (0..1_000_000)
        .map(|n| format!("{n:06}"))
        .find(|candidate| !window.contains(candidate))
        .unwrap();
    for (index, input) in [wrong_totp.as_str(), "no es un código"].iter().enumerate() {
        let n = u8::try_from(index).unwrap() + 10;
        let (outcome, hashes) = second_step(&pool, n, input).await;
        assert!(
            matches!(outcome, SecondStepOutcome::Failure),
            "{input}: {outcome:?}"
        );
        assert_eq!(hashes, 0, "{input}");
    }
}
