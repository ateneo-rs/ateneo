// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;

use sqlx::PgConnection;
use sqlx::types::time::OffsetDateTime;

pub const FREE_FAILURES: usize = 4;
pub const STREAK_RESET: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_WAIT: Duration = Duration::from_secs(15 * 60);
pub const ACCOUNT_LIMIT: i64 = 20;
pub const ACCOUNT_WINDOW: Duration = Duration::from_secs(60 * 60);
pub const IP_LIMIT: i64 = 30;
pub const IP_WINDOW: Duration = Duration::from_secs(15 * 60);
pub const KNOWN_PLACE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const STREAK_ROWS: i64 = 9;

const STREAK_SQL: &str = "SELECT occurred_at FROM login_attempts \
     WHERE email_hash = $1 \
       AND (($2::cidr IS NULL AND ip IS NULL) OR ip <<= $2::cidr) \
       AND NOT success AND reason NOT IN ('throttled', 'second_factor') \
       AND occurred_at <= $3 \
       AND id > coalesce(( \
           SELECT max(id) FROM login_attempts \
           WHERE email_hash = $1 \
             AND (($2::cidr IS NULL AND ip IS NULL) OR ip <<= $2::cidr) \
             AND success AND occurred_at <= $3 \
       ), 0) \
     ORDER BY occurred_at DESC, id DESC \
     LIMIT $4";

const ACCOUNT_SQL: &str = "SELECT count(*), max(occurred_at) FROM login_attempts \
     WHERE email_hash = $1 \
       AND NOT success AND reason NOT IN ('throttled', 'second_factor') \
       AND occurred_at > $2 AND occurred_at <= $3";

const IP_SQL: &str = "SELECT count(*), max(occurred_at) FROM login_attempts \
     WHERE ip <<= $1::cidr \
       AND NOT success AND reason NOT IN ('throttled', 'second_factor') \
       AND occurred_at > $2 AND occurred_at <= $3";

const KNOWN_SQL: &str = "SELECT EXISTS ( \
         SELECT 1 FROM login_attempts \
         WHERE email_hash = $1 AND ip <<= $2::cidr AND success \
           AND occurred_at > $3 AND occurred_at <= $4 \
     )";

const RECORDED_ACCOUNT_IP_SQL: &str = "SELECT EXISTS ( \
         SELECT 1 FROM login_attempts \
         WHERE reason = 'throttled' AND email_hash = $1 \
           AND (($2::cidr IS NULL AND ip IS NULL) OR ip <<= $2::cidr) \
           AND occurred_at >= $3 \
     )";

const RECORDED_ACCOUNT_SQL: &str = "SELECT EXISTS ( \
         SELECT 1 FROM login_attempts \
         WHERE reason = 'throttled' AND email_hash = $1 AND occurred_at >= $2 \
     )";

const RECORDED_IP_SQL: &str = "SELECT EXISTS ( \
         SELECT 1 FROM login_attempts \
         WHERE reason = 'throttled' AND ip <<= $1::cidr AND occurred_at >= $2 \
     )";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    AccountIp,
    Account,
    Ip,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AccountIp => "account_ip",
            Self::Account => "account",
            Self::Ip => "ip",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    pub scope: Scope,
    pub started_at: OffsetDateTime,
    pub until: OffsetDateTime,
}

impl Wait {
    pub fn retry_after(&self, now: OffsetDateTime) -> Duration {
        Duration::try_from(self.until - now).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub streak: Vec<OffsetDateTime>,
    pub account: i64,
    pub account_latest: Option<OffsetDateTime>,
    pub ip: i64,
    pub ip_latest: Option<OffsetDateTime>,
    pub known: bool,
}

pub fn network(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => format!("{v4}/32"),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            let prefix = Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0);
            format!("{prefix}/64")
        }
    }
}

pub fn streak_length(failures_newest_first: &[OffsetDateTime], now: OffsetDateTime) -> usize {
    let mut previous = now;
    let mut length = 0;
    for &at in failures_newest_first {
        if at + STREAK_RESET <= previous {
            break;
        }
        length += 1;
        previous = at;
    }
    length
}

pub fn streak_delay(length: usize) -> Option<Duration> {
    let exponent = length.checked_sub(FREE_FAILURES + 1)?;
    let minutes = if exponent >= 4 { 15 } else { 1u64 << exponent };
    Some(Duration::from_secs(minutes * 60).min(MAX_WAIT))
}

impl Counts {
    pub fn streak_length(&self, now: OffsetDateTime) -> usize {
        streak_length(&self.streak, now)
    }

    pub fn wait(&self, now: OffsetDateTime) -> Option<Wait> {
        let mut waits = Vec::new();
        if let (Some(delay), Some(&latest)) =
            (streak_delay(self.streak_length(now)), self.streak.first())
        {
            waits.push(Wait {
                scope: Scope::AccountIp,
                started_at: latest,
                until: latest + delay,
            });
        }
        if !self.known {
            if let (true, Some(latest)) = (self.account >= ACCOUNT_LIMIT, self.account_latest) {
                waits.push(Wait {
                    scope: Scope::Account,
                    started_at: latest,
                    until: latest + MAX_WAIT,
                });
            }
            if let (true, Some(latest)) = (self.ip >= IP_LIMIT, self.ip_latest) {
                waits.push(Wait {
                    scope: Scope::Ip,
                    started_at: latest,
                    until: latest + MAX_WAIT,
                });
            }
        }
        waits
            .into_iter()
            .filter(|wait| wait.until > now)
            .max_by_key(|wait| wait.until)
    }

    pub fn started(&self, now: OffsetDateTime) -> Vec<(Scope, Duration)> {
        let mut started = Vec::new();
        let length = self.streak_length(now);
        if length == FREE_FAILURES + 1
            && let Some(delay) = streak_delay(length)
        {
            started.push((Scope::AccountIp, delay));
        }
        if self.account == ACCOUNT_LIMIT {
            started.push((Scope::Account, MAX_WAIT));
        }
        if self.ip == IP_LIMIT {
            started.push((Scope::Ip, MAX_WAIT));
        }
        started
    }
}

pub async fn counts(
    conn: &mut PgConnection,
    email_hash: &[u8; 32],
    network: Option<&str>,
    now: OffsetDateTime,
) -> sqlx::Result<Counts> {
    let streak: Vec<OffsetDateTime> = sqlx::query_scalar(STREAK_SQL)
        .bind(&email_hash[..])
        .bind(network)
        .bind(now)
        .bind(STREAK_ROWS)
        .fetch_all(&mut *conn)
        .await?;
    let (account, account_latest): (i64, Option<OffsetDateTime>) = sqlx::query_as(ACCOUNT_SQL)
        .bind(&email_hash[..])
        .bind(now - ACCOUNT_WINDOW)
        .bind(now)
        .fetch_one(&mut *conn)
        .await?;
    let mut counts = Counts {
        streak,
        account,
        account_latest,
        ..Counts::default()
    };
    if let Some(network) = network {
        let (ip, ip_latest): (i64, Option<OffsetDateTime>) = sqlx::query_as(IP_SQL)
            .bind(network)
            .bind(now - IP_WINDOW)
            .bind(now)
            .fetch_one(&mut *conn)
            .await?;
        counts.ip = ip;
        counts.ip_latest = ip_latest;
        counts.known = sqlx::query_scalar(KNOWN_SQL)
            .bind(&email_hash[..])
            .bind(network)
            .bind(now - KNOWN_PLACE)
            .bind(now)
            .fetch_one(&mut *conn)
            .await?;
    }
    Ok(counts)
}

pub async fn rejection_recorded(
    conn: &mut PgConnection,
    email_hash: &[u8; 32],
    network: Option<&str>,
    wait: &Wait,
) -> sqlx::Result<bool> {
    match (wait.scope, network) {
        (Scope::AccountIp, _) => {
            sqlx::query_scalar(RECORDED_ACCOUNT_IP_SQL)
                .bind(&email_hash[..])
                .bind(network)
                .bind(wait.started_at)
                .fetch_one(conn)
                .await
        }
        (Scope::Account, _) | (Scope::Ip, None) => {
            sqlx::query_scalar(RECORDED_ACCOUNT_SQL)
                .bind(&email_hash[..])
                .bind(wait.started_at)
                .fetch_one(conn)
                .await
        }
        (Scope::Ip, Some(network)) => {
            sqlx::query_scalar(RECORDED_IP_SQL)
                .bind(network)
                .bind(wait.started_at)
                .fetch_one(conn)
                .await
        }
    }
}
