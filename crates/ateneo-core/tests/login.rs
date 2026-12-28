// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use argon2::{Algorithm, Argon2, Params, PasswordHasher, Version};
use ateneo_core::auth::hashing;
use ateneo_core::auth::keys::{EncryptionKey, LOGIN_EMAIL_LABEL, LoginEmailKey};
use ateneo_core::auth::login::{self, LoginOutcome, ReauthOutcome};
use ateneo_core::auth::password::Password;
use ateneo_core::auth::session::{self, Client};
use ateneo_core::auth::throttle;
use hmac::{Hmac, KeyInit, Mac};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use tokio::task::JoinSet;

const PASSWORD: &str = "nubes moradas sobre quito";
const WRONG: &str = "esta no es la clave correcta";
const EMAIL: &str = "persona@ejemplo.edu";
const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
const ONE: Duration = Duration::from_secs(MINUTE);
const FIFTEEN: Duration = Duration::from_secs(15 * MINUTE);

fn base() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap()
}

fn at(seconds: u64) -> OffsetDateTime {
    base() + Duration::from_secs(seconds)
}

fn key() -> LoginEmailKey {
    EncryptionKey::new(1, [7u8; 32]).login_email_key()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the functions under test take an optional address"
)]
fn v4(n: u32) -> Option<IpAddr> {
    Some(IpAddr::V4(Ipv4Addr::from(0x0A00_0000 + n)))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the functions under test take an optional address"
)]
fn v6(text: &str) -> Option<IpAddr> {
    Some(IpAddr::V6(text.parse::<Ipv6Addr>().unwrap()))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap();
    mac.update(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&mac.finalize().into_bytes());
    out
}

async fn account(
    pool: &PgPool,
    email: &str,
    password: Option<&str>,
    kind: &str,
    status: &str,
) -> Uuid {
    let hash = match password {
        Some(password) => Some(hashing::hash(password).await.unwrap()),
        None => None,
    };
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (kind, display_name, status, password_hash, disabled_at) \
         VALUES ($1, 'Persona de prueba', $2, $3, CASE WHEN $2 = 'disabled' THEN now() END) \
         RETURNING id",
    )
    .bind(kind)
    .bind(status)
    .bind(hash)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO user_emails (user_id, email, is_primary) VALUES ($1, $2, true)")
        .bind(id)
        .bind(email)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn staff(pool: &PgPool) -> Uuid {
    ateneo_core::db::migrate(pool).await.unwrap();
    account(pool, EMAIL, Some(PASSWORD), "staff", "active").await
}

async fn attempt(
    pool: &PgPool,
    email: &str,
    password: &str,
    ip: Option<IpAddr>,
    now: OffsetDateTime,
) -> LoginOutcome {
    let client = Client {
        ip,
        user_agent: Some("Navegador de prueba"),
    };
    let password = Password::new(password);
    login::login(pool, &key(), email, &password, client, now)
        .await
        .unwrap()
}

fn wait_of(outcome: &LoginOutcome) -> Option<Duration> {
    match outcome {
        LoginOutcome::Throttled { retry_after } => Some(*retry_after),
        _ => None,
    }
}

async fn fail(pool: &PgPool, email: &str, ip: Option<IpAddr>, now: OffsetDateTime) {
    let outcome = attempt(pool, email, WRONG, ip, now).await;
    assert!(matches!(outcome, LoginOutcome::Failure), "{outcome:?}");
}

async fn fail_times(pool: &PgPool, times: usize, ip: Option<IpAddr>, now: OffsetDateTime) {
    for _ in 0..times {
        fail(pool, EMAIL, ip, now).await;
    }
}

async fn wait_at(pool: &PgPool, ip: Option<IpAddr>, now: OffsetDateTime) -> Option<Duration> {
    wait_of(&attempt(pool, EMAIL, WRONG, ip, now).await)
}

async fn count(pool: &PgPool, sql: &'static str, value: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(value)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn audit_count(pool: &PgPool, action: &str) -> i64 {
    count(
        pool,
        "SELECT count(*) FROM audit_log WHERE action = $1",
        action,
    )
    .await
}

async fn auth_audits(pool: &PgPool) -> i64 {
    count(
        pool,
        "SELECT count(*) FROM audit_log WHERE action LIKE $1",
        "auth.%",
    )
    .await
}

async fn attempts_with_reason(pool: &PgPool, reason: &str) -> i64 {
    count(
        pool,
        "SELECT count(*) FROM login_attempts WHERE reason = $1",
        reason,
    )
    .await
}

async fn build_streak(pool: &PgPool, ip: Option<IpAddr>) -> OffsetDateTime {
    fail_times(pool, 5, ip, at(0)).await;
    let mut now = at(0);
    for delay in [1, 2, 4, 8] {
        now += Duration::from_secs(delay * MINUTE);
        fail(pool, EMAIL, ip, now).await;
    }
    now
}

#[test]
fn login_email_hash_uses_a_derived_key() {
    let main = [7u8; 32];
    let key = EncryptionKey::new(1, main);
    let derived = key.login_email_key();
    let hash = derived.email_hash("Persona@Ejemplo.EDU");

    assert_eq!(hash, derived.email_hash("  persona@ejemplo.edu "));
    let expected = hmac_sha256(&hmac_sha256(&main, LOGIN_EMAIL_LABEL), EMAIL.as_bytes());
    assert_eq!(hash, expected);
    assert_ne!(hash, hmac_sha256(&main, EMAIL.as_bytes()));
    let plain: [u8; 32] = Sha256::digest(EMAIL.as_bytes()).into();
    assert_ne!(hash, plain);
    let other = EncryptionKey::new(2, [8u8; 32]).login_email_key();
    assert_ne!(hash, other.email_hash(EMAIL));
}

#[test]
fn keys_never_show_their_bytes() {
    let key = EncryptionKey::new(3, [7u8; 32]);
    let shown = format!("{key:?} {:?}", key.login_email_key());
    assert_eq!(
        shown,
        "EncryptionKey { id: 3, bytes: [REDACTED] } LoginEmailKey([REDACTED])"
    );
    assert_eq!(key.id(), 3);
}

#[test]
fn networks_group_ipv6_by_slash_64() {
    assert_eq!(throttle::network(v4(5).unwrap()), "10.0.0.5/32");
    assert_eq!(
        throttle::network(v6("2001:db8:1:2:3:4:5:6").unwrap()),
        "2001:db8:1:2::/64"
    );
}

#[test]
fn streak_waits_double_up_to_fifteen_minutes() {
    let minutes: Vec<Option<u64>> = (0..=12)
        .map(|length| throttle::streak_delay(length).map(|wait| wait.as_secs() / 60))
        .collect();
    assert_eq!(
        minutes,
        vec![
            None,
            None,
            None,
            None,
            None,
            Some(1),
            Some(2),
            Some(4),
            Some(8),
            Some(15),
            Some(15),
            Some(15),
            Some(15)
        ]
    );
}

#[test]
fn streaks_end_after_a_day_without_failures() {
    let now = at(10 * DAY);
    let close = [
        now - Duration::from_secs(HOUR),
        now - Duration::from_secs(23 * HOUR),
    ];
    assert_eq!(throttle::streak_length(&close, now), 2);
    let gap = [
        now - Duration::from_secs(HOUR),
        now - Duration::from_secs(HOUR + DAY),
    ];
    assert_eq!(throttle::streak_length(&gap, now), 1);
    let old = [now - Duration::from_secs(DAY)];
    assert_eq!(throttle::streak_length(&old, now), 0);
}

#[sqlx::test(migrations = false)]
async fn the_right_password_opens_a_session(pool: PgPool) {
    let user_id = staff(&pool).await;
    let outcome = attempt(&pool, "Persona@Ejemplo.edu", PASSWORD, v4(1), at(0)).await;
    let LoginOutcome::Success(new) = outcome else {
        panic!("{outcome:?}");
    };

    let current = session::check(&pool, &new.token.to_text(), at(10))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.user_id, user_id);
    assert!(!current.mfa);

    let (success, owner): (bool, Option<Uuid>) =
        sqlx::query_as("SELECT success, user_id FROM login_attempts")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(success);
    assert_eq!(owner, Some(user_id));

    let details: Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'auth.login.success'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(details["factor"], "password");
    assert_eq!(details["reauth"], false);
    assert_eq!(details["rehashed"], false);
    assert_eq!(details["session_id"], new.id.to_string());
}

#[sqlx::test(migrations = false)]
async fn signing_in_still_deletes_old_sessions_and_attempts(pool: PgPool) {
    staff(&pool).await;
    let first = attempt(&pool, EMAIL, PASSWORD, v4(1), at(0)).await;
    assert!(matches!(first, LoginOutcome::Success(_)), "{first:?}");

    let later = attempt(&pool, EMAIL, PASSWORD, v4(1), at(92 * DAY)).await;
    let LoginOutcome::Success(new) = later else {
        panic!("{later:?}");
    };

    let left: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM sessions")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, vec![new.id]);
    let attempts: i64 = sqlx::query_scalar("SELECT count(*) FROM login_attempts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(attempts, 1);
}

#[sqlx::test(migrations = false)]
async fn every_failure_looks_the_same(pool: PgPool) {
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
    account(&pool, EMAIL, Some(PASSWORD), "staff", "active").await;

    let cases = [
        ("nadie@ejemplo.edu", PASSWORD, "unknown_email"),
        ("sin-clave@ejemplo.edu", PASSWORD, "no_password"),
        ("apagada@ejemplo.edu", PASSWORD, "disabled"),
        ("lector@ejemplo.edu", PASSWORD, "not_staff"),
        (EMAIL, WRONG, "bad_password"),
    ];
    for (email, password, reason) in cases {
        let outcome = attempt(&pool, email, password, v4(1), at(0)).await;
        assert!(
            matches!(outcome, LoginOutcome::Failure),
            "{email}: {outcome:?}"
        );
        assert_eq!(attempts_with_reason(&pool, reason).await, 1, "{reason}");
    }
    assert_eq!(auth_audits(&pool).await, 0);
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sessions, 0);
}

#[sqlx::test(migrations = false)]
async fn emails_are_never_stored_in_clear(pool: PgPool) {
    staff(&pool).await;
    fail_times(&pool, 5, v4(1), at(0)).await;
    attempt(&pool, EMAIL, WRONG, v4(1), at(1)).await;
    attempt(&pool, EMAIL, PASSWORD, v4(2), at(2)).await;
    attempt(&pool, "nadie@ejemplo.edu", WRONG, v4(3), at(3)).await;

    for sql in [
        "SELECT count(*) FROM login_attempts t WHERE t::text ILIKE '%' || $1 || '%'",
        "SELECT count(*) FROM audit_log t WHERE t::text ILIKE '%' || $1 || '%'",
    ] {
        assert_eq!(count(&pool, sql, "ejemplo.edu").await, 0, "{sql}");
    }
}

#[sqlx::test(migrations = false)]
async fn old_hashes_are_upgraded_on_login(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    let user_id = account(&pool, EMAIL, None, "staff", "active").await;
    let params = Params::new(19_456, 2, 1, None).unwrap();
    let old = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(PASSWORD.as_bytes())
        .unwrap()
        .to_string();
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
        .bind(user_id)
        .bind(old)
        .execute(&pool)
        .await
        .unwrap();

    let outcome = attempt(&pool, EMAIL, PASSWORD, v4(1), at(0)).await;
    assert!(matches!(outcome, LoginOutcome::Success(_)), "{outcome:?}");
    let stored: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        stored.starts_with("$argon2id$v=19$m=47104,t=1,p=1$"),
        "{stored}"
    );
    let details: Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'auth.login.success'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(details["rehashed"], true);
}

async fn confirm_totp(pool: &PgPool, user_id: Uuid) {
    sqlx::query(
        "INSERT INTO user_totp (user_id, secret_ciphertext, nonce, key_id, confirmed_at) \
         VALUES ($1, '\\x01', '\\x000000000000000000000000', 1, now())",
    )
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn accounts_with_totp_get_no_session_yet(pool: PgPool) {
    let user_id = staff(&pool).await;
    confirm_totp(&pool, user_id).await;

    let outcome = attempt(&pool, EMAIL, PASSWORD, v4(1), at(0)).await;
    let LoginOutcome::SecondFactorRequired { challenge } = outcome else {
        panic!("{outcome:?}");
    };
    let stored: (Uuid, Vec<u8>) =
        sqlx::query_as("SELECT user_id, token_hash FROM login_challenges")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, (user_id, challenge.hash().to_vec()));
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sessions, 0);
    assert_eq!(attempts_with_reason(&pool, "second_factor").await, 1);
    assert_eq!(audit_count(&pool, "auth.login.success").await, 0);
}

#[sqlx::test(migrations = false)]
async fn waits_start_at_the_fifth_failure_and_double(pool: PgPool) {
    staff(&pool).await;
    fail_times(&pool, 4, v4(1), at(0)).await;
    fail(&pool, EMAIL, v4(1), at(0)).await;
    assert_eq!(wait_at(&pool, v4(1), at(0)).await, Some(ONE));

    let mut now = at(0);
    for (delay, next) in [(1, 2), (2, 4), (4, 8), (8, 15), (15, 15)] {
        now += Duration::from_secs(delay * MINUTE);
        fail(&pool, EMAIL, v4(1), now).await;
        assert_eq!(
            wait_at(&pool, v4(1), now).await,
            Some(Duration::from_secs(next * MINUTE)),
            "{delay}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn the_streak_survives_quiet_hours_but_not_a_quiet_day(pool: PgPool) {
    staff(&pool).await;
    let last = build_streak(&pool, v4(1)).await;

    let later = last + FIFTEEN;
    fail(&pool, EMAIL, v4(1), later).await;
    assert_eq!(wait_at(&pool, v4(1), later).await, Some(FIFTEEN));

    let much_later = later + Duration::from_secs(23 * HOUR);
    fail(&pool, EMAIL, v4(1), much_later).await;
    assert_eq!(wait_at(&pool, v4(1), much_later).await, Some(FIFTEEN));

    let next_day = much_later + Duration::from_secs(DAY);
    fail_times(&pool, 5, v4(1), next_day).await;
    assert_eq!(wait_at(&pool, v4(1), next_day).await, Some(ONE));
}

#[sqlx::test(migrations = false)]
async fn logging_in_resets_the_streak(pool: PgPool) {
    staff(&pool).await;
    fail_times(&pool, 5, v4(1), at(0)).await;
    assert_eq!(wait_at(&pool, v4(1), at(0)).await, Some(ONE));

    let outcome = attempt(&pool, EMAIL, PASSWORD, v4(1), at(60)).await;
    assert!(matches!(outcome, LoginOutcome::Success(_)), "{outcome:?}");
    fail_times(&pool, 5, v4(1), at(60)).await;
    assert_eq!(wait_at(&pool, v4(1), at(60)).await, Some(ONE));
}

#[sqlx::test(migrations = false)]
async fn waits_do_not_spread_to_other_ips_or_accounts(pool: PgPool) {
    staff(&pool).await;
    fail_times(&pool, 5, v4(1), at(0)).await;
    assert_eq!(wait_at(&pool, v4(1), at(0)).await, Some(ONE));

    fail(&pool, EMAIL, v4(2), at(0)).await;
    fail(&pool, "otra@ejemplo.edu", v4(1), at(0)).await;
}

#[sqlx::test(migrations = false)]
async fn unknown_emails_wait_like_real_ones(pool: PgPool) {
    staff(&pool).await;
    for _ in 0..5 {
        fail(&pool, "nadie@ejemplo.edu", v4(1), at(0)).await;
    }
    let outcome = attempt(&pool, "nadie@ejemplo.edu", WRONG, v4(1), at(0)).await;
    assert_eq!(wait_of(&outcome), Some(ONE));
    assert_eq!(audit_count(&pool, "auth.throttled").await, 0);
}

#[sqlx::test(migrations = false)]
async fn ipv6_addresses_in_one_slash_64_share_a_streak(pool: PgPool) {
    staff(&pool).await;
    for host in 1..=5 {
        fail(&pool, EMAIL, v6(&format!("2001:db8::{host}")), at(0)).await;
    }
    assert_eq!(wait_at(&pool, v6("2001:db8::ffff"), at(0)).await, Some(ONE));
    fail(&pool, EMAIL, v6("2001:db8:0:1::1"), at(0)).await;
}

#[sqlx::test(migrations = false)]
async fn insisting_during_a_wait_does_not_extend_it(pool: PgPool) {
    staff(&pool).await;
    fail_times(&pool, 5, v4(1), at(0)).await;
    for _ in 0..10 {
        assert_eq!(
            wait_at(&pool, v4(1), at(30)).await,
            Some(Duration::from_secs(30))
        );
    }
    fail(&pool, EMAIL, v4(1), at(60)).await;
}

#[sqlx::test(migrations = false)]
async fn fifty_rejections_leave_one_audit_entry_and_one_attempt(pool: PgPool) {
    staff(&pool).await;
    fail_times(&pool, 5, v4(1), at(0)).await;
    for _ in 0..50 {
        assert!(wait_at(&pool, v4(1), at(10)).await.is_some());
    }

    assert_eq!(audit_count(&pool, "auth.throttled").await, 1);
    assert_eq!(auth_audits(&pool).await, 1);
    assert_eq!(attempts_with_reason(&pool, "throttled").await, 1);
    let details: Value =
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'auth.throttled'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(details["scope"], "account_ip");
    assert_eq!(details["retry_after_seconds"], 60);
}

#[sqlx::test(migrations = false)]
async fn failures_with_unknown_emails_do_not_fill_the_audit_log(pool: PgPool) {
    staff(&pool).await;
    for n in 0..50 {
        fail(&pool, &format!("nadie{n}@ejemplo.edu"), v4(100 + n), at(0)).await;
    }
    assert_eq!(auth_audits(&pool).await, 0);
}

#[sqlx::test(migrations = false)]
async fn thirty_failures_from_one_ip_block_it(pool: PgPool) {
    staff(&pool).await;
    for n in 0..29 {
        fail(&pool, &format!("nadie{n}@ejemplo.edu"), v4(1), at(0)).await;
    }
    fail(&pool, "nadie29@ejemplo.edu", v4(1), at(0)).await;
    let outcome = attempt(&pool, "nueva@ejemplo.edu", WRONG, v4(1), at(0)).await;
    assert_eq!(wait_of(&outcome), Some(FIFTEEN));
    assert_eq!(wait_at(&pool, v4(1), at(0)).await, Some(FIFTEEN));
    fail(&pool, "nueva@ejemplo.edu", v4(2), at(0)).await;

    let (target, details): (Option<String>, Value) = sqlx::query_as(
        "SELECT target_type, details FROM audit_log WHERE action = 'auth.throttled'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(target, None);
    assert_eq!(details["scope"], "ip");
}

async fn fail_from_many_ips(pool: &PgPool, times: u32, now: OffsetDateTime) {
    for n in 0..times {
        let ip = if n == 0 {
            v6("2001:db8:aa::1")
        } else {
            v4(1000 + n)
        };
        fail(pool, EMAIL, ip, now).await;
    }
}

#[sqlx::test(migrations = false)]
async fn twenty_failures_from_any_ips_make_the_account_wait(pool: PgPool) {
    staff(&pool).await;
    fail_from_many_ips(&pool, 19, at(0)).await;
    fail(&pool, EMAIL, v4(5000), at(0)).await;
    assert_eq!(wait_at(&pool, v4(5001), at(0)).await, Some(FIFTEEN));
    assert_eq!(audit_count(&pool, "auth.throttled").await, 1);
    let scope: String = sqlx::query_scalar(
        "SELECT details->>'scope' FROM audit_log WHERE action = 'auth.throttled'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(scope, "account");

    let later = at(15 * MINUTE);
    fail(&pool, EMAIL, v4(5002), later).await;
    assert_eq!(wait_at(&pool, v4(5003), later).await, Some(FIFTEEN));
}

#[sqlx::test(migrations = false)]
async fn known_places_skip_the_account_limit(pool: PgPool) {
    staff(&pool).await;
    let home = v4(1);
    let outcome = attempt(&pool, EMAIL, PASSWORD, home, at(0)).await;
    assert!(matches!(outcome, LoginOutcome::Success(_)), "{outcome:?}");

    fail_from_many_ips(&pool, 20, at(10)).await;
    assert_eq!(wait_at(&pool, v4(9000), at(10)).await, Some(FIFTEEN));
    let outcome = attempt(&pool, EMAIL, PASSWORD, home, at(20)).await;
    assert!(matches!(outcome, LoginOutcome::Success(_)), "{outcome:?}");
}

#[sqlx::test(migrations = false)]
async fn places_stop_being_known_after_thirty_days(pool: PgPool) {
    staff(&pool).await;
    let home = v4(1);
    let outcome = attempt(&pool, EMAIL, PASSWORD, home, at(0)).await;
    assert!(matches!(outcome, LoginOutcome::Success(_)), "{outcome:?}");

    let later = at(31 * DAY);
    fail_from_many_ips(&pool, 20, later).await;
    let outcome = attempt(&pool, EMAIL, PASSWORD, home, later).await;
    assert_eq!(wait_of(&outcome), Some(FIFTEEN));
}

#[sqlx::test(migrations = false)]
async fn a_pending_second_factor_does_not_make_a_place_known(pool: PgPool) {
    let user_id = staff(&pool).await;
    confirm_totp(&pool, user_id).await;
    let new_place = v4(1);
    let outcome = attempt(&pool, EMAIL, PASSWORD, new_place, at(0)).await;
    assert!(
        matches!(outcome, LoginOutcome::SecondFactorRequired { .. }),
        "{outcome:?}"
    );

    fail_from_many_ips(&pool, 20, at(10)).await;
    let outcome = attempt(&pool, EMAIL, PASSWORD, new_place, at(10)).await;
    assert_eq!(wait_of(&outcome), Some(FIFTEEN));
}

#[sqlx::test(migrations = false)]
async fn parallel_attempts_cannot_skip_the_limit(pool: PgPool) {
    staff(&pool).await;
    let mut tasks = JoinSet::new();
    for _ in 0..10 {
        let pool = pool.clone();
        tasks.spawn(async move { attempt(&pool, EMAIL, WRONG, v4(1), at(0)).await });
    }
    let mut failures = 0;
    let mut waits = 0;
    while let Some(outcome) = tasks.join_next().await {
        match outcome.unwrap() {
            LoginOutcome::Failure => failures += 1,
            LoginOutcome::Throttled { .. } => waits += 1,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!((failures, waits), (5, 5));
}

#[sqlx::test(migrations = false)]
async fn reauthentication_replaces_the_token(pool: PgPool) {
    staff(&pool).await;
    let LoginOutcome::Success(first) = attempt(&pool, EMAIL, PASSWORD, v4(1), at(0)).await else {
        panic!("login failed");
    };
    let old = first.token.to_text();
    let client = Client {
        ip: v4(1),
        user_agent: None,
    };

    let password = Password::new(PASSWORD);
    let wrong = login::reauthenticate(&pool, &key(), &old, &Password::new(WRONG), client, at(60))
        .await
        .unwrap();
    assert!(matches!(wrong, ReauthOutcome::Failure), "{wrong:?}");
    let invalid = login::reauthenticate(&pool, &key(), "no-es-un-token", &password, client, at(60))
        .await
        .unwrap();
    assert!(
        matches!(invalid, ReauthOutcome::InvalidSession),
        "{invalid:?}"
    );

    let renewed = login::reauthenticate(&pool, &key(), &old, &password, client, at(120))
        .await
        .unwrap();
    let ReauthOutcome::Renewed(second) = renewed else {
        panic!("{renewed:?}");
    };
    assert!(
        session::check(&pool, &old, at(180))
            .await
            .unwrap()
            .is_none()
    );
    let current = session::check(&pool, &second.token.to_text(), at(180))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.authenticated_at, at(120));
    let reauths: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log \
         WHERE action = 'auth.login.success' AND details->>'reauth' = 'true'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reauths, 1);
}
