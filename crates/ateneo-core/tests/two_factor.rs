// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use ateneo_core::auth::challenge;
use ateneo_core::auth::hashing;
use ateneo_core::auth::keys::EncryptionKey;
use ateneo_core::auth::login::{self, LoginOutcome, ReauthOutcome, SecondStepOutcome};
use ateneo_core::auth::password::Password;
use ateneo_core::auth::recovery::RecoveryCode;
use ateneo_core::auth::session::{self, Client};
use ateneo_core::auth::totp::{self, Algorithm, DIGITS, STEP_SECONDS, TotpSeed};
use ateneo_core::auth::two_factor::{self, TwoFactorOutcome};
use serde_json::Value;
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use tokio::task::JoinSet;

const PASSWORD: &str = "nubes moradas sobre quito";
const EMAIL: &str = "persona@ejemplo.edu";

fn key() -> EncryptionKey {
    EncryptionKey::new(1, [7u8; 32])
}

fn at(seconds: u64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap() + Duration::from_secs(seconds)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the functions under test take an optional address"
)]
fn ip(n: u8) -> Option<IpAddr> {
    Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, n)))
}

fn client(ip: Option<IpAddr>) -> Client<'static> {
    Client {
        ip,
        user_agent: None,
    }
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

fn wrong_code(seed: &TotpSeed, now: OffsetDateTime) -> String {
    let step = Duration::from_secs(STEP_SECONDS);
    let window = [
        code(seed, now - step),
        code(seed, now),
        code(seed, now + step),
    ];
    (0..1_000_000)
        .map(|n| format!("{n:06}"))
        .find(|candidate| !window.contains(candidate))
        .unwrap()
}

async fn staff(pool: &PgPool) -> Uuid {
    ateneo_core::db::migrate(pool).await.unwrap();
    let hash = hashing::hash(PASSWORD).await.unwrap();
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (kind, display_name, status, password_hash) \
         VALUES ('staff', 'Persona de prueba', 'active', $1) RETURNING id",
    )
    .bind(hash)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO user_emails (user_id, email, is_primary) VALUES ($1, $2, true)")
        .bind(id)
        .bind(EMAIL)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn password_login(pool: &PgPool, from: Option<IpAddr>, now: OffsetDateTime) -> LoginOutcome {
    login::login(
        pool,
        &key().login_email_key(),
        EMAIL,
        &Password::new(PASSWORD),
        client(from),
        now,
    )
    .await
    .unwrap()
}

async fn session_token(pool: &PgPool, from: Option<IpAddr>, now: OffsetDateTime) -> String {
    let LoginOutcome::Success(new) = password_login(pool, from, now).await else {
        panic!("expected a session");
    };
    new.token.to_text().to_string()
}

async fn enable(pool: &PgPool, token: &str, now: OffsetDateTime) -> (TotpSeed, Vec<RecoveryCode>) {
    let TwoFactorOutcome::Done(seed) = two_factor::begin(pool, &key(), token, now).await.unwrap()
    else {
        panic!("begin failed");
    };
    let outcome = two_factor::confirm(pool, &key(), token, &code(&seed, now), ip(1), now)
        .await
        .unwrap();
    let TwoFactorOutcome::Done(codes) = outcome else {
        panic!("{outcome:?}");
    };
    (seed, codes)
}

async fn enabled_account(pool: &PgPool) -> (Uuid, TotpSeed, Vec<RecoveryCode>) {
    let user_id = staff(pool).await;
    let token = session_token(pool, ip(1), at(0)).await;
    let (seed, codes) = enable(pool, &token, at(0)).await;
    (user_id, seed, codes)
}

async fn challenge_text(pool: &PgPool, from: Option<IpAddr>, now: OffsetDateTime) -> String {
    let outcome = password_login(pool, from, now).await;
    let LoginOutcome::SecondFactorRequired { challenge } = outcome else {
        panic!("{outcome:?}");
    };
    challenge.to_text().to_string()
}

async fn second(
    pool: &PgPool,
    challenge: &str,
    code: &str,
    from: Option<IpAddr>,
    now: OffsetDateTime,
) -> SecondStepOutcome {
    login::login_second_step(pool, &key(), challenge, code, client(from), now)
        .await
        .unwrap()
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn challenges(pool: &PgPool) -> i64 {
    count(pool, "SELECT count(*) FROM login_challenges").await
}

#[sqlx::test(migrations = false)]
async fn totp_completes_the_login_with_a_two_step_session(pool: PgPool) {
    let (user_id, seed, _) = enabled_account(&pool).await;
    let challenge = challenge_text(&pool, ip(1), at(60)).await;
    assert_eq!(challenges(&pool).await, 1);

    let outcome = second(&pool, &challenge, &code(&seed, at(60)), ip(1), at(60)).await;
    let SecondStepOutcome::Success(new) = outcome else {
        panic!("{outcome:?}");
    };
    let mfa: bool = sqlx::query_scalar("SELECT mfa FROM sessions WHERE id = $1")
        .bind(new.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(mfa);
    assert_eq!(challenges(&pool).await, 0);

    let attempt: (bool, String, Option<Uuid>) = sqlx::query_as(
        "SELECT success, factor, user_id FROM login_attempts ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(attempt, (true, "totp".to_string(), Some(user_id)));
    let details: Value = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'auth.login.success' ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(details["factor"], "totp");

    let again = second(&pool, &challenge, &code(&seed, at(60)), ip(1), at(60)).await;
    assert!(matches!(again, SecondStepOutcome::Failure), "{again:?}");
}

#[sqlx::test(migrations = false)]
async fn a_totp_code_works_only_once(pool: PgPool) {
    let (_, seed, _) = enabled_account(&pool).await;
    let first = challenge_text(&pool, ip(1), at(60)).await;
    let used = code(&seed, at(60));
    assert!(matches!(
        second(&pool, &first, &used, ip(1), at(60)).await,
        SecondStepOutcome::Success(_)
    ));
    let next = challenge_text(&pool, ip(1), at(61)).await;
    let outcome = second(&pool, &next, &used, ip(1), at(61)).await;
    assert!(matches!(outcome, SecondStepOutcome::Failure), "{outcome:?}");
    let reason: String =
        sqlx::query_scalar("SELECT reason FROM login_attempts ORDER BY id DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(reason, "bad_code");
}

#[sqlx::test(migrations = false)]
async fn the_code_used_to_enable_cannot_log_in(pool: PgPool) {
    let (user_id, seed, _) = enabled_account(&pool).await;
    let step = totp::time_step(at(0).unix_timestamp(), STEP_SECONDS).unwrap();
    assert_eq!(
        step,
        totp::time_step(at(10).unix_timestamp(), STEP_SECONDS).unwrap()
    );
    let used: Option<i64> =
        sqlx::query_scalar("SELECT last_used_step FROM user_totp WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(used, Some(i64::try_from(step).unwrap()));

    let challenge = challenge_text(&pool, ip(1), at(10)).await;
    let outcome = second(&pool, &challenge, &code(&seed, at(0)), ip(1), at(10)).await;
    assert!(matches!(outcome, SecondStepOutcome::Failure), "{outcome:?}");
    let attempt: (bool, String, String) = sqlx::query_as(
        "SELECT success, factor, reason FROM login_attempts ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(attempt, (false, "totp".to_string(), "bad_code".to_string()));
    assert_eq!(
        count(&pool, "SELECT count(*) FROM sessions WHERE mfa").await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn a_challenge_only_works_from_its_network(pool: PgPool) {
    let (_, seed, _) = enabled_account(&pool).await;
    let challenge = challenge_text(&pool, ip(1), at(60)).await;
    let elsewhere = second(&pool, &challenge, &code(&seed, at(60)), ip(2), at(60)).await;
    assert!(
        matches!(elsewhere, SecondStepOutcome::Failure),
        "{elsewhere:?}"
    );
    let without_ip = second(&pool, &challenge, &code(&seed, at(60)), None, at(60)).await;
    assert!(
        matches!(without_ip, SecondStepOutcome::Failure),
        "{without_ip:?}"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM login_attempts WHERE factor = 'totp'"
        )
        .await,
        0
    );

    let home = second(&pool, &challenge, &code(&seed, at(60)), ip(1), at(60)).await;
    assert!(matches!(home, SecondStepOutcome::Success(_)), "{home:?}");
}

#[sqlx::test(migrations = false)]
async fn a_challenge_without_ip_only_works_without_ip(pool: PgPool) {
    let (_, seed, _) = enabled_account(&pool).await;
    let challenge = challenge_text(&pool, None, at(60)).await;
    let network: Option<String> = sqlx::query_scalar("SELECT network::text FROM login_challenges")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(network, None);

    let with_ip = second(&pool, &challenge, &code(&seed, at(60)), ip(1), at(60)).await;
    assert!(matches!(with_ip, SecondStepOutcome::Failure), "{with_ip:?}");
    let without_ip = second(&pool, &challenge, &code(&seed, at(60)), None, at(60)).await;
    assert!(
        matches!(without_ip, SecondStepOutcome::Success(_)),
        "{without_ip:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn a_challenge_expires_after_five_minutes(pool: PgPool) {
    let (_, seed, _) = enabled_account(&pool).await;
    let challenge = challenge_text(&pool, ip(1), at(60)).await;
    let late = at(60) + challenge::LIFETIME;
    let outcome = second(&pool, &challenge, &code(&seed, late), ip(1), late).await;
    assert!(matches!(outcome, SecondStepOutcome::Failure), "{outcome:?}");

    let fresh = challenge_text(&pool, ip(1), at(60)).await;
    let almost = at(60) + challenge::LIFETIME - Duration::from_secs(1);
    let outcome = second(&pool, &fresh, &code(&seed, almost), ip(1), almost).await;
    assert!(
        matches!(outcome, SecondStepOutcome::Success(_)),
        "{outcome:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn the_fifth_failure_deletes_the_challenge(pool: PgPool) {
    let (_, seed, _) = enabled_account(&pool).await;
    let challenge = challenge_text(&pool, ip(1), at(60)).await;
    let wrong = wrong_code(&seed, at(60));
    for expected in 1..=4i16 {
        let outcome = second(&pool, &challenge, &wrong, ip(1), at(60)).await;
        assert!(matches!(outcome, SecondStepOutcome::Failure), "{outcome:?}");
        let failures: i16 = sqlx::query_scalar("SELECT failures FROM login_challenges")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(failures, expected);
    }
    let fifth = second(&pool, &challenge, &wrong, ip(1), at(60)).await;
    assert!(matches!(fifth, SecondStepOutcome::Failure), "{fifth:?}");
    assert_eq!(challenges(&pool).await, 0);

    let after_wait = at(60 + 120);
    let sixth = second(
        &pool,
        &challenge,
        &code(&seed, after_wait),
        ip(1),
        after_wait,
    )
    .await;
    assert!(matches!(sixth, SecondStepOutcome::Failure), "{sixth:?}");
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM login_attempts WHERE reason = 'bad_code'"
        )
        .await,
        5
    );
}

#[sqlx::test(migrations = false)]
async fn ten_parallel_wrong_codes_cannot_pass_and_end_the_challenge(pool: PgPool) {
    let (_, seed, _) = enabled_account(&pool).await;
    let challenge = challenge_text(&pool, ip(1), at(60)).await;
    let wrong = wrong_code(&seed, at(60));
    let mut tasks = JoinSet::new();
    for _ in 0..10 {
        let pool = pool.clone();
        let challenge = challenge.clone();
        let wrong = wrong.clone();
        tasks.spawn(async move { second(&pool, &challenge, &wrong, ip(1), at(60)).await });
    }
    let mut failures = 0;
    let mut waits = 0;
    while let Some(outcome) = tasks.join_next().await {
        match outcome.unwrap() {
            SecondStepOutcome::Failure => failures += 1,
            SecondStepOutcome::Throttled { .. } => waits += 1,
            other @ SecondStepOutcome::Success(_) => panic!("{other:?}"),
        }
    }
    assert_eq!(failures + waits, 10);
    assert_eq!(challenges(&pool).await, 0);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM sessions WHERE mfa").await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn the_same_totp_code_in_parallel_opens_one_session(pool: PgPool) {
    let (_, seed, _) = enabled_account(&pool).await;
    let first = challenge_text(&pool, ip(1), at(60)).await;
    let other = challenge_text(&pool, ip(1), at(60)).await;
    let shared = code(&seed, at(60));
    let mut tasks = JoinSet::new();
    for challenge in [first, other] {
        let pool = pool.clone();
        let shared = shared.clone();
        tasks.spawn(async move { second(&pool, &challenge, &shared, ip(1), at(60)).await });
    }
    let mut successes = 0;
    while let Some(outcome) = tasks.join_next().await {
        if matches!(outcome.unwrap(), SecondStepOutcome::Success(_)) {
            successes += 1;
        }
    }
    assert_eq!(successes, 1);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM sessions WHERE mfa").await,
        1
    );
}

#[sqlx::test(migrations = false)]
async fn the_same_recovery_code_in_parallel_opens_one_session(pool: PgPool) {
    let (user_id, _, codes) = enabled_account(&pool).await;
    let first = challenge_text(&pool, ip(1), at(60)).await;
    let other = challenge_text(&pool, ip(1), at(60)).await;
    let shared = codes[0].to_text().to_string();
    let mut tasks = JoinSet::new();
    for challenge in [first, other] {
        let pool = pool.clone();
        let shared = shared.clone();
        tasks.spawn(async move { second(&pool, &challenge, &shared, ip(1), at(60)).await });
    }
    let mut successes = 0;
    while let Some(outcome) = tasks.join_next().await {
        if matches!(outcome.unwrap(), SecondStepOutcome::Success(_)) {
            successes += 1;
        }
    }
    assert_eq!(successes, 1);
    let used: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM user_recovery_codes WHERE user_id = $1 AND used_at IS NOT NULL",
    )
    .bind(user_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(used, 1);
}

#[sqlx::test(migrations = false)]
async fn a_recovery_code_logs_in_once_and_makes_the_place_known(pool: PgPool) {
    let (_, _, codes) = enabled_account(&pool).await;
    let chosen = &codes[3];
    let challenge = challenge_text(&pool, ip(1), at(60)).await;
    let lowercase = chosen.to_text().to_lowercase();
    let outcome = second(&pool, &challenge, &lowercase, ip(1), at(60)).await;
    assert!(
        matches!(outcome, SecondStepOutcome::Success(_)),
        "{outcome:?}"
    );

    let attempt: (bool, String) =
        sqlx::query_as("SELECT success, factor FROM login_attempts ORDER BY id DESC LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(attempt, (true, "recovery_code".to_string()));
    let details: Value = sqlx::query_scalar(
        "SELECT details FROM audit_log WHERE action = 'auth.recovery_code.used'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(details["slot"], "D");
    assert_eq!(details["remaining"], 9);

    let next = challenge_text(&pool, ip(1), at(61)).await;
    let reused = second(&pool, &next, &chosen.to_text(), ip(1), at(61)).await;
    assert!(matches!(reused, SecondStepOutcome::Failure), "{reused:?}");
}

#[sqlx::test(migrations = false)]
async fn a_disabled_account_or_removed_totp_ends_the_challenge(pool: PgPool) {
    let (user_id, seed, _) = enabled_account(&pool).await;
    let challenge = challenge_text(&pool, ip(1), at(60)).await;
    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();
    let outcome = second(&pool, &challenge, &code(&seed, at(60)), ip(1), at(60)).await;
    assert!(matches!(outcome, SecondStepOutcome::Failure), "{outcome:?}");
    assert_eq!(challenges(&pool).await, 0);

    sqlx::query("UPDATE users SET status = 'active', disabled_at = NULL WHERE id = $1")
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();
    let challenge = challenge_text(&pool, ip(1), at(61)).await;
    sqlx::query("DELETE FROM user_totp WHERE user_id = $1")
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();
    let outcome = second(&pool, &challenge, &code(&seed, at(61)), ip(1), at(61)).await;
    assert!(matches!(outcome, SecondStepOutcome::Failure), "{outcome:?}");
    assert_eq!(challenges(&pool).await, 0);
}

#[sqlx::test(migrations = false)]
async fn the_purge_removes_only_expired_challenges(pool: PgPool) {
    enabled_account(&pool).await;
    challenge_text(&pool, ip(1), at(60)).await;
    challenge_text(&pool, ip(1), at(400)).await;
    let mut tx = pool.begin().await.unwrap();
    let purged = session::purge(&mut tx, at(60) + challenge::LIFETIME)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(purged.challenges, 1);
    assert_eq!(challenges(&pool).await, 1);
}

#[sqlx::test(migrations = false)]
async fn the_second_step_still_deletes_old_sessions(pool: PgPool) {
    let (_, seed, _) = enabled_account(&pool).await;
    let later = at(92 * 24 * 60 * 60);
    let challenge = challenge_text(&pool, ip(1), later).await;
    assert_eq!(count(&pool, "SELECT count(*) FROM sessions").await, 1);

    let outcome = second(&pool, &challenge, &code(&seed, later), ip(1), later).await;
    let SecondStepOutcome::Success(new) = outcome else {
        panic!("{outcome:?}");
    };

    let left: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM sessions")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, vec![new.id]);
}

#[sqlx::test(migrations = false)]
async fn changes_need_a_recent_password(pool: PgPool) {
    let user_id = staff(&pool).await;
    let token = session_token(&pool, ip(1), at(0)).await;

    let stale = two_factor::begin(&pool, &key(), &token, at(360))
        .await
        .unwrap();
    assert!(
        matches!(stale, TwoFactorOutcome::ReauthRequired),
        "{stale:?}"
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM user_totp").await, 0);

    let fresh = session_token(&pool, ip(1), at(400)).await;
    let TwoFactorOutcome::Done(seed) = two_factor::begin(&pool, &key(), &fresh, at(640))
        .await
        .unwrap()
    else {
        panic!("begin failed");
    };
    let late = at(760);
    let stale = two_factor::confirm(&pool, &key(), &fresh, &code(&seed, late), ip(1), late)
        .await
        .unwrap();
    assert!(
        matches!(stale, TwoFactorOutcome::ReauthRequired),
        "{stale:?}"
    );
    let confirmed: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT confirmed_at FROM user_totp WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(confirmed, None);

    let ReauthOutcome::Renewed(renewed) = login::reauthenticate(
        &pool,
        &key().login_email_key(),
        &fresh,
        &Password::new(PASSWORD),
        client(ip(1)),
        late,
    )
    .await
    .unwrap() else {
        panic!("reauthentication failed");
    };
    let renewed = renewed.token.to_text();
    let done = two_factor::confirm(&pool, &key(), &renewed, &code(&seed, late), ip(1), late)
        .await
        .unwrap();
    let TwoFactorOutcome::Done(codes) = done else {
        panic!("{done:?}");
    };

    let much_later = late + Duration::from_secs(360);
    let regenerate = two_factor::regenerate_codes(&pool, &renewed, ip(1), much_later)
        .await
        .unwrap();
    assert!(
        matches!(regenerate, TwoFactorOutcome::ReauthRequired),
        "{regenerate:?}"
    );
    let disable = two_factor::disable(
        &pool,
        &key(),
        &renewed,
        &codes[0].to_text(),
        ip(1),
        much_later,
    )
    .await
    .unwrap();
    assert!(
        matches!(disable, TwoFactorOutcome::ReauthRequired),
        "{disable:?}"
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM user_totp").await, 1);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM user_recovery_codes WHERE used_at IS NULL"
        )
        .await,
        10
    );

    let within = late + Duration::from_secs(240);
    let regenerate = two_factor::regenerate_codes(&pool, &renewed, ip(1), within)
        .await
        .unwrap();
    assert!(
        matches!(regenerate, TwoFactorOutcome::Done(_)),
        "{regenerate:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn confirming_with_a_wrong_code_does_not_count_as_a_login_failure(pool: PgPool) {
    staff(&pool).await;
    let token = session_token(&pool, ip(1), at(0)).await;
    let TwoFactorOutcome::Done(seed) = two_factor::begin(&pool, &key(), &token, at(0))
        .await
        .unwrap()
    else {
        panic!("begin failed");
    };
    let outcome = two_factor::confirm(
        &pool,
        &key(),
        &token,
        &wrong_code(&seed, at(0)),
        ip(1),
        at(0),
    )
    .await
    .unwrap();
    assert!(
        matches!(outcome, TwoFactorOutcome::WrongCode),
        "{outcome:?}"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM login_attempts WHERE factor <> 'password'"
        )
        .await,
        0
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM user_recovery_codes").await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn begin_and_confirm_respect_the_current_state(pool: PgPool) {
    staff(&pool).await;
    let token = session_token(&pool, ip(1), at(0)).await;
    let outcome = two_factor::confirm(&pool, &key(), &token, "123456", ip(1), at(0))
        .await
        .unwrap();
    assert!(
        matches!(outcome, TwoFactorOutcome::NotStarted),
        "{outcome:?}"
    );

    let first = two_factor::begin(&pool, &key(), &token, at(0))
        .await
        .unwrap();
    let TwoFactorOutcome::Done(old_seed) = first else {
        panic!("{first:?}");
    };
    let second_begin = two_factor::begin(&pool, &key(), &token, at(1))
        .await
        .unwrap();
    let TwoFactorOutcome::Done(new_seed) = second_begin else {
        panic!("{second_begin:?}");
    };
    let outcome = two_factor::confirm(&pool, &key(), &token, &code(&old_seed, at(1)), ip(1), at(1))
        .await
        .unwrap();
    if code(&old_seed, at(1)) != code(&new_seed, at(1)) {
        assert!(
            matches!(outcome, TwoFactorOutcome::WrongCode),
            "{outcome:?}"
        );
    }
    let outcome = two_factor::confirm(&pool, &key(), &token, &code(&new_seed, at(1)), ip(1), at(1))
        .await
        .unwrap();
    assert!(matches!(outcome, TwoFactorOutcome::Done(_)), "{outcome:?}");

    let again = two_factor::begin(&pool, &key(), &token, at(2))
        .await
        .unwrap();
    assert!(
        matches!(again, TwoFactorOutcome::AlreadyEnabled),
        "{again:?}"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM audit_log WHERE action = 'auth.2fa.enable'"
        )
        .await,
        1
    );
}

#[sqlx::test(migrations = false)]
async fn disable_needs_a_valid_code_and_removes_everything(pool: PgPool) {
    let (user_id, seed, _) = enabled_account(&pool).await;
    let token = session_token_after_second_step(&pool, &seed, at(60)).await;
    challenge_text(&pool, ip(1), at(61)).await;

    let wrong = two_factor::disable(
        &pool,
        &key(),
        &token,
        &wrong_code(&seed, at(90)),
        ip(1),
        at(90),
    )
    .await
    .unwrap();
    assert!(matches!(wrong, TwoFactorOutcome::WrongCode), "{wrong:?}");
    let attempt: (bool, String, String) = sqlx::query_as(
        "SELECT success, factor, reason FROM login_attempts ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(attempt, (false, "totp".to_string(), "bad_code".to_string()));
    assert_eq!(count(&pool, "SELECT count(*) FROM user_totp").await, 1);

    let done = two_factor::disable(&pool, &key(), &token, &code(&seed, at(90)), ip(1), at(90))
        .await
        .unwrap();
    assert!(matches!(done, TwoFactorOutcome::Done(())), "{done:?}");
    for sql in [
        "SELECT count(*) FROM user_totp WHERE user_id = $1",
        "SELECT count(*) FROM user_recovery_codes WHERE user_id = $1",
        "SELECT count(*) FROM login_challenges WHERE user_id = $1",
    ] {
        let left: i64 = sqlx::query_scalar(sql)
            .bind(user_id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0, "{sql}");
    }
    let details: Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'auth.2fa.disable'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(details["factor"], "totp");

    let again = two_factor::disable(&pool, &key(), &token, &code(&seed, at(91)), ip(1), at(91))
        .await
        .unwrap();
    assert!(matches!(again, TwoFactorOutcome::NotEnabled), "{again:?}");
}

#[sqlx::test(migrations = false)]
async fn disable_accepts_a_recovery_code(pool: PgPool) {
    let (_, seed, codes) = enabled_account(&pool).await;
    let token = session_token_after_second_step(&pool, &seed, at(60)).await;
    let done = two_factor::disable(&pool, &key(), &token, &codes[9].to_text(), ip(1), at(90))
        .await
        .unwrap();
    assert!(matches!(done, TwoFactorOutcome::Done(())), "{done:?}");
    let details: Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'auth.2fa.disable'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(details["factor"], "recovery_code");
    assert_eq!(
        count(&pool, "SELECT count(*) FROM user_recovery_codes").await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn regenerating_replaces_the_codes(pool: PgPool) {
    let (_, seed, old) = enabled_account(&pool).await;
    let token = session_token_after_second_step(&pool, &seed, at(60)).await;
    let outcome = two_factor::regenerate_codes(&pool, &token, ip(1), at(90))
        .await
        .unwrap();
    let TwoFactorOutcome::Done(fresh) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(fresh.len(), 10);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM user_recovery_codes").await,
        10
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM audit_log WHERE action = 'auth.recovery_codes.regenerate'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM audit_log WHERE action = 'auth.2fa.enable'"
        )
        .await,
        1
    );

    let challenge = challenge_text(&pool, ip(1), at(100)).await;
    let outcome = second(&pool, &challenge, &old[0].to_text(), ip(1), at(100)).await;
    if old[0].digits() != fresh[0].digits() {
        assert!(matches!(outcome, SecondStepOutcome::Failure), "{outcome:?}");
    }
    let challenge = challenge_text(&pool, ip(1), at(101)).await;
    let outcome = second(&pool, &challenge, &fresh[0].to_text(), ip(1), at(101)).await;
    assert!(
        matches!(outcome, SecondStepOutcome::Success(_)),
        "{outcome:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn no_secret_reaches_the_audit_log(pool: PgPool) {
    let (_, seed, codes) = enabled_account(&pool).await;
    let challenge = challenge_text(&pool, ip(1), at(60)).await;
    let totp_code = code(&seed, at(60));
    let SecondStepOutcome::Success(new) =
        second(&pool, &challenge, &totp_code, ip(1), at(60)).await
    else {
        panic!("login failed");
    };
    let token = new.token.to_text().to_string();
    let other = challenge_text(&pool, ip(1), at(61)).await;
    second(&pool, &other, &codes[1].to_text(), ip(1), at(61)).await;
    two_factor::regenerate_codes(&pool, &token, ip(1), at(62))
        .await
        .unwrap();

    let logged: Vec<String> = sqlx::query_scalar("SELECT details::text FROM audit_log")
        .fetch_all(&pool)
        .await
        .unwrap();
    let all = logged.join("\n");
    let mut secrets = vec![
        seed.to_base32().to_string(),
        totp_code,
        challenge,
        other,
        token,
    ];
    for code in &codes {
        secrets.push(code.digits().to_string());
        secrets.push(code.to_text().to_string());
    }
    for secret in secrets {
        assert!(!all.contains(&secret), "{secret} in {all}");
    }
}

#[sqlx::test(migrations = false)]
async fn status_counts_seeds_the_key_cannot_read(pool: PgPool) {
    enabled_account(&pool).await;
    let pending_user: Uuid = sqlx::query_scalar(
        "INSERT INTO users (kind, display_name, status) \
         VALUES ('staff', 'Activación a medias', 'active') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO user_totp (user_id, secret_ciphertext, nonce, key_id) \
         VALUES ($1, '\\x01', '\\x000000000000000000000000', 2)",
    )
    .bind(pending_user)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        two_factor::unreadable_seeds(&pool, Some(&key()))
            .await
            .unwrap(),
        0
    );
    let other = EncryptionKey::new(2, [7u8; 32]);
    assert_eq!(
        two_factor::unreadable_seeds(&pool, Some(&other))
            .await
            .unwrap(),
        1
    );
    assert_eq!(two_factor::unreadable_seeds(&pool, None).await.unwrap(), 1);
}

async fn session_token_after_second_step(
    pool: &PgPool,
    seed: &TotpSeed,
    now: OffsetDateTime,
) -> String {
    let challenge = challenge_text(pool, ip(1), now).await;
    let outcome = second(pool, &challenge, &code(seed, now), ip(1), now).await;
    let SecondStepOutcome::Success(new) = outcome else {
        panic!("{outcome:?}");
    };
    new.token.to_text().to_string()
}
