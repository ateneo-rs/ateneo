// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::IpAddr;

use serde_json::{Map, Value};
use sqlx::PgExecutor;
use sqlx::types::Uuid;

pub const INSTALL_INIT: &str = "install.init";
pub const CONFIG_SET: &str = "config.set";
pub const LOGIN_SUCCESS: &str = "auth.login.success";
pub const LOGOUT: &str = "auth.logout";
pub const SESSION_CLOSED_OLDEST: &str = "auth.session.closed_oldest";
pub const THROTTLED: &str = "auth.throttled";
pub const TWO_FACTOR_ENABLE: &str = "auth.2fa.enable";
pub const TWO_FACTOR_DISABLE: &str = "auth.2fa.disable";
pub const RECOVERY_CODE_USED: &str = "auth.recovery_code.used";
pub const RECOVERY_CODES_REGENERATE: &str = "auth.recovery_codes.regenerate";
pub const AUTHZ_DENIED: &str = "authz.denied";
pub const ROLE_CREATE: &str = "role.create";
pub const ROLE_UPDATE: &str = "role.update";
pub const ROLE_DELETE: &str = "role.delete";
pub const ROLE_ASSIGN: &str = "role.assign";
pub const ROLE_UNASSIGN: &str = "role.unassign";
pub const USER_DISABLE: &str = "user.disable";
pub const USER_ENABLE: &str = "user.enable";
pub const ADMIN_CREATE: &str = "admin.create";
pub const ADMIN_RESET: &str = "admin.reset";
pub const MODULE_ENABLE: &str = "module.enable";
pub const MODULE_DISABLE: &str = "module.disable";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    Console,
    System,
    User(Uuid),
}

impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::System => "system",
            Self::User(_) => "user",
        }
    }

    pub fn id(self) -> Option<Uuid> {
        match self {
            Self::User(id) => Some(id),
            Self::Console | Self::System => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry<'a> {
    pub actor: Actor,
    pub action: &'a str,
    pub target_type: Option<&'a str>,
    pub target_id: Option<&'a str>,
    pub details: Value,
    pub ip: Option<IpAddr>,
}

impl<'a> Entry<'a> {
    pub fn new(actor: Actor, action: &'a str) -> Self {
        Self {
            actor,
            action,
            target_type: None,
            target_id: None,
            details: Value::Object(Map::new()),
            ip: None,
        }
    }

    pub fn console(action: &'a str) -> Self {
        Self::new(Actor::Console, action)
    }

    #[must_use]
    pub fn target(mut self, kind: &'a str, id: &'a str) -> Self {
        self.target_type = Some(kind);
        self.target_id = Some(id);
        self
    }

    #[must_use]
    pub fn details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }

    #[must_use]
    pub fn ip(mut self, ip: Option<IpAddr>) -> Self {
        self.ip = ip;
        self
    }
}

pub async fn record<'e>(executor: impl PgExecutor<'e>, entry: &Entry<'_>) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "INSERT INTO audit_log (actor_kind, actor_id, action, target_type, target_id, details, ip) \
         VALUES ($1, $2, $3, $4, $5, $6, $7::inet) RETURNING id",
    )
    .bind(entry.actor.as_str())
    .bind(entry.actor.id())
    .bind(entry.action)
    .bind(entry.target_type)
    .bind(entry.target_id)
    .bind(&entry.details)
    .bind(entry.ip.map(|ip| ip.to_string()))
    .fetch_one(executor)
    .await
}
