// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use ateneo_core::auth::session::{self, Client, NewSession, RevokeReason, SENSITIVE_IDLE_TIMEOUT};
use ateneo_core::auth::token::{TOKEN_TEXT_LEN, Token};
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

fn base() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap()
}

fn at(seconds: u64) -> OffsetDateTime {
    base() + Duration::from_secs(seconds)
}

fn client() -> Client<'static> {
    Client {
        ip: Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))),
        user_agent: Some("Navegador de prueba"),
    }
}

async fn setup(pool: &PgPool) -> Uuid {
    ateneo_core::db::migrate(pool).await.unwrap();
    sqlx::query_scalar(
        "INSERT INTO users (kind, display_name) VALUES ('staff', 'Persona de prueba') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn open(pool: &PgPool, user_id: Uuid, now: OffsetDateTime) -> NewSession {
    let mut tx = pool.begin().await.unwrap();
    let new = session::create(&mut tx, user_id, false, client(), now)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    new
}

async fn reason(pool: &PgPool, id: Uuid) -> Option<String> {
    sqlx::query_scalar("SELECT revoke_reason FROM sessions WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn audit_count(pool: &PgPool, action: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = $1")
        .bind(action)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[test]
fn tokens_are_random_and_parse_back() {
    let first = Token::generate().unwrap();
    let second = Token::generate().unwrap();
    let text = first.to_text();
    assert_eq!(text.len(), TOKEN_TEXT_LEN);
    assert_ne!(text, second.to_text());
    assert_eq!(Token::parse(&text).unwrap().hash(), first.hash());
    let shown = format!("{first:?}");
    assert_eq!(shown, "Token([REDACTED])");
    assert!(!shown.contains(text.as_str()));
}

#[test]
fn malformed_tokens_are_rejected() {
    let text = Token::generate().unwrap().to_text();
    assert!(Token::parse(&text[..42]).is_none());
    assert!(Token::parse(&format!("{}A", text.as_str())).is_none());
    assert!(Token::parse(&"!".repeat(43)).is_none());
    assert!(Token::parse(&format!("{}=", &text[..42])).is_none());
    assert!(Token::parse("").is_none());
}

#[sqlx::test(migrations = false)]
async fn only_the_token_hash_is_stored(pool: PgPool) {
    let user_id = setup(&pool).await;
    let new = open(&pool, user_id, at(0)).await;
    let text = new.token.to_text();

    let (stored, row): (Vec<u8>, String) =
        sqlx::query_as("SELECT token_hash, s::text FROM sessions s WHERE id = $1")
            .bind(new.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, new.token.hash());
    assert!(!row.contains(text.as_str()));
}

#[sqlx::test(migrations = false)]
async fn sessions_close_after_thirty_minutes_without_use(pool: PgPool) {
    let user_id = setup(&pool).await;
    let kept = open(&pool, user_id, at(0)).await;
    let lost = open(&pool, user_id, at(0)).await;

    let found = session::check(&pool, &kept.token.to_text(), at(29 * MINUTE))
        .await
        .unwrap();
    assert_eq!(found.map(|session| session.id), Some(kept.id));

    let gone = session::check(&pool, &lost.token.to_text(), at(31 * MINUTE))
        .await
        .unwrap();
    assert!(gone.is_none());
    assert_eq!(reason(&pool, lost.id).await.as_deref(), Some("expired"));
}

#[sqlx::test(migrations = false)]
async fn use_extends_idle_time_but_not_the_twelve_hours(pool: PgPool) {
    let user_id = setup(&pool).await;
    let new = open(&pool, user_id, at(0)).await;
    let text = new.token.to_text();

    let mut now = 0;
    while now + 25 * MINUTE < 12 * HOUR {
        now += 25 * MINUTE;
        assert!(
            session::check(&pool, &text, at(now))
                .await
                .unwrap()
                .is_some(),
            "{now}"
        );
    }
    assert!(
        session::check(&pool, &text, at(12 * HOUR))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(reason(&pool, new.id).await.as_deref(), Some("expired"));
}

#[sqlx::test(migrations = false)]
async fn last_seen_is_written_at_most_once_a_minute(pool: PgPool) {
    let user_id = setup(&pool).await;
    let new = open(&pool, user_id, at(0)).await;
    let text = new.token.to_text();
    let last_seen = || async {
        sqlx::query_scalar::<_, OffsetDateTime>("SELECT last_seen_at FROM sessions WHERE id = $1")
            .bind(new.id)
            .fetch_one(&pool)
            .await
            .unwrap()
    };

    let seen = session::check(&pool, &text, at(30)).await.unwrap().unwrap();
    assert_eq!(seen.last_seen_at, at(0));
    assert_eq!(last_seen().await, at(0));

    let seen = session::check(&pool, &text, at(90)).await.unwrap().unwrap();
    assert_eq!(seen.last_seen_at, at(90));
    assert_eq!(last_seen().await, at(90));
}

#[sqlx::test(migrations = false)]
async fn logout_closes_the_session(pool: PgPool) {
    let user_id = setup(&pool).await;
    let new = open(&pool, user_id, at(0)).await;
    let text = new.token.to_text();

    assert!(
        session::logout(&pool, &text, client().ip, at(10))
            .await
            .unwrap()
    );
    assert!(
        session::check(&pool, &text, at(20))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(reason(&pool, new.id).await.as_deref(), Some("logout"));
    assert_eq!(audit_count(&pool, "auth.logout").await, 1);
    assert!(
        !session::logout(&pool, &text, client().ip, at(30))
            .await
            .unwrap()
    );
    assert_eq!(audit_count(&pool, "auth.logout").await, 1);
}

#[sqlx::test(migrations = false)]
async fn disabled_accounts_lose_their_sessions(pool: PgPool) {
    let user_id = setup(&pool).await;
    let first = open(&pool, user_id, at(0)).await;
    let second = open(&pool, user_id, at(0)).await;

    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .unwrap();
    let closed = session::revoke_all(&mut tx, user_id, RevokeReason::Disabled, at(5))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert_eq!(closed, 2);
    for new in [first, second] {
        assert!(
            session::check(&pool, &new.token.to_text(), at(10))
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(reason(&pool, new.id).await.as_deref(), Some("disabled"));
    }
}

#[sqlx::test(migrations = false)]
async fn a_disabled_account_cannot_use_an_open_session(pool: PgPool) {
    let user_id = setup(&pool).await;
    let new = open(&pool, user_id, at(0)).await;
    sqlx::query("UPDATE users SET status = 'disabled', disabled_at = now() WHERE id = $1")
        .bind(user_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        session::check(&pool, &new.token.to_text(), at(10))
            .await
            .unwrap()
            .is_none()
    );
}

#[sqlx::test(migrations = false)]
async fn the_sixth_session_closes_the_oldest(pool: PgPool) {
    let user_id = setup(&pool).await;
    let mut sessions = Vec::new();
    for second in 0..6 {
        sessions.push(open(&pool, user_id, at(second)).await);
    }

    let oldest = &sessions[0];
    assert!(
        session::check(&pool, &oldest.token.to_text(), at(10))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(reason(&pool, oldest.id).await.as_deref(), Some("oldest"));
    for new in &sessions[1..] {
        assert!(
            session::check(&pool, &new.token.to_text(), at(10))
                .await
                .unwrap()
                .is_some()
        );
    }
    assert_eq!(audit_count(&pool, "auth.session.closed_oldest").await, 1);
}

#[sqlx::test(migrations = false)]
async fn replacing_a_session_changes_the_token(pool: PgPool) {
    let user_id = setup(&pool).await;
    let old = open(&pool, user_id, at(0)).await;
    let current = session::check(&pool, &old.token.to_text(), at(10))
        .await
        .unwrap()
        .unwrap();

    let mut tx = pool.begin().await.unwrap();
    let new = session::replace(&mut tx, &current, client(), at(20))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert_ne!(new.token.to_text(), old.token.to_text());
    assert!(
        session::check(&pool, &old.token.to_text(), at(30))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(reason(&pool, old.id).await.as_deref(), Some("replaced"));
    let renewed = session::check(&pool, &new.token.to_text(), at(30))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(renewed.authenticated_at, at(20));
}

#[sqlx::test(migrations = false)]
async fn closing_the_other_sessions_keeps_the_current_one(pool: PgPool) {
    let user_id = setup(&pool).await;
    let sessions = [
        open(&pool, user_id, at(0)).await,
        open(&pool, user_id, at(1)).await,
        open(&pool, user_id, at(2)).await,
    ];
    let current = session::check(&pool, &sessions[1].token.to_text(), at(10))
        .await
        .unwrap()
        .unwrap();

    let closed = session::revoke_others(&pool, &current, RevokeReason::Password, at(20))
        .await
        .unwrap();
    assert_eq!(closed, 2);
    assert_eq!(
        reason(&pool, sessions[0].id).await.as_deref(),
        Some("password")
    );
    assert_eq!(
        reason(&pool, sessions[2].id).await.as_deref(),
        Some("password")
    );
    assert!(
        session::check(&pool, &sessions[1].token.to_text(), at(30))
            .await
            .unwrap()
            .is_some()
    );
}

#[sqlx::test(migrations = false)]
async fn recent_authentication_lasts_five_minutes(pool: PgPool) {
    let user_id = setup(&pool).await;
    let new = open(&pool, user_id, at(0)).await;
    let current = session::check(&pool, &new.token.to_text(), at(10))
        .await
        .unwrap()
        .unwrap();
    assert!(current.recently_authenticated(at(5 * MINUTE)));
    assert!(!current.recently_authenticated(at(5 * MINUTE + 1)));
}

#[sqlx::test(migrations = false)]
async fn old_sessions_and_attempts_are_purged_after_ninety_days(pool: PgPool) {
    let user_id = setup(&pool).await;
    let now = at(200 * DAY);

    let closed_long_ago = open(&pool, user_id, now - Duration::from_secs(92 * DAY)).await;
    let mut tx = pool.begin().await.unwrap();
    session::revoke_all(
        &mut tx,
        user_id,
        RevokeReason::Logout,
        now - Duration::from_secs(91 * DAY),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let closed_recently = open(&pool, user_id, now - Duration::from_secs(89 * DAY + HOUR)).await;
    let mut tx = pool.begin().await.unwrap();
    session::revoke_all(
        &mut tx,
        user_id,
        RevokeReason::Logout,
        now - Duration::from_secs(89 * DAY),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let expired_long_ago = open(&pool, user_id, now - Duration::from_secs(95 * DAY)).await;
    let idle_past_cutoff = open(
        &pool,
        user_id,
        now - Duration::from_secs(90 * DAY + 45 * MINUTE),
    )
    .await;
    let open_now = open(&pool, user_id, now - Duration::from_secs(MINUTE)).await;

    for (days, hash) in [(91, 1u8), (1, 2u8)] {
        sqlx::query(
            "INSERT INTO login_attempts (occurred_at, email_hash, success, factor, reason) \
             VALUES ($1, $2, false, 'password', 'bad_password')",
        )
        .bind(now - Duration::from_secs(days * DAY))
        .bind(vec![hash; 32])
        .execute(&pool)
        .await
        .unwrap();
    }

    let mut tx = pool.begin().await.unwrap();
    let purged = session::purge(&mut tx, now).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!((purged.sessions, purged.attempts), (3, 1));

    let left: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM sessions ORDER BY created_at")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, vec![closed_recently.id, open_now.id]);
    assert!(!left.contains(&closed_long_ago.id));
    assert!(!left.contains(&expired_long_ago.id));
    assert!(!left.contains(&idle_past_cutoff.id));
}

async fn give_role(pool: &PgPool, user_id: Uuid, key: &str) {
    sqlx::query(
        "INSERT INTO role_assignments (user_id, role_id) \
         SELECT $1, id FROM roles WHERE key = $2",
    )
    .bind(user_id)
    .bind(key)
    .execute(pool)
    .await
    .unwrap();
}

async fn give_custom_role(pool: &PgPool, user_id: Uuid, permission: &str) {
    let role_id: Uuid =
        sqlx::query_scalar("INSERT INTO roles (name) VALUES ('Seguridad') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO role_permissions (role_id, permission) VALUES ($1, $2)")
        .bind(role_id)
        .bind(permission)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO role_assignments (user_id, role_id) VALUES ($1, $2)")
        .bind(user_id)
        .bind(role_id)
        .execute(pool)
        .await
        .unwrap();
}

async fn assert_fifteen_minutes(pool: &PgPool, user_id: Uuid) {
    let kept = open(pool, user_id, at(0)).await;
    let lost = open(pool, user_id, at(0)).await;

    let found = session::check(pool, &kept.token.to_text(), at(14 * MINUTE))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, kept.id);
    assert_eq!(found.idle_timeout, SENSITIVE_IDLE_TIMEOUT);

    let gone = session::check(pool, &lost.token.to_text(), at(16 * MINUTE))
        .await
        .unwrap();
    assert!(gone.is_none());
    assert_eq!(reason(pool, lost.id).await.as_deref(), Some("expired"));
}

#[sqlx::test(migrations = false)]
async fn super_admin_sessions_close_after_fifteen_minutes_without_use(pool: PgPool) {
    let user_id = setup(&pool).await;
    give_role(&pool, user_id, "super_admin").await;
    assert_fifteen_minutes(&pool, user_id).await;
}

#[sqlx::test(migrations = false)]
async fn sensitive_permissions_close_sessions_after_fifteen_minutes(pool: PgPool) {
    let user_id = setup(&pool).await;
    give_custom_role(&pool, user_id, "security.manage").await;
    assert_fifteen_minutes(&pool, user_id).await;
}

#[sqlx::test(migrations = false)]
async fn managing_modules_closes_sessions_after_fifteen_minutes(pool: PgPool) {
    let user_id = setup(&pool).await;
    give_custom_role(&pool, user_id, "modules.manage").await;
    assert_fifteen_minutes(&pool, user_id).await;
}

#[sqlx::test(migrations = false)]
async fn other_roles_keep_thirty_minutes(pool: PgPool) {
    let user_id = setup(&pool).await;
    give_role(&pool, user_id, "depositor").await;
    let new = open(&pool, user_id, at(0)).await;
    let found = session::check(&pool, &new.token.to_text(), at(29 * MINUTE))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.idle_timeout, session::IDLE_TIMEOUT);
}

#[sqlx::test(migrations = false)]
async fn a_sensitive_role_given_mid_session_applies_fifteen_minutes(pool: PgPool) {
    let user_id = setup(&pool).await;
    let new = open(&pool, user_id, at(0)).await;
    let text = new.token.to_text();
    assert!(
        session::check(&pool, &text, at(10 * MINUTE))
            .await
            .unwrap()
            .is_some()
    );
    give_role(&pool, user_id, "admin").await;
    let gone = session::check(&pool, &text, at(26 * MINUTE)).await.unwrap();
    assert!(gone.is_none());
    assert_eq!(reason(&pool, new.id).await.as_deref(), Some("expired"));
}

#[sqlx::test(migrations = false)]
async fn a_new_session_closes_idle_sensitive_ones_as_expired(pool: PgPool) {
    let user_id = setup(&pool).await;
    give_role(&pool, user_id, "super_admin").await;
    let idle = open(&pool, user_id, at(0)).await;
    open(&pool, user_id, at(20 * MINUTE)).await;
    assert_eq!(reason(&pool, idle.id).await.as_deref(), Some("expired"));
}
