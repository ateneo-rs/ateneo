// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

mod health;
mod migrate;
mod overview;
mod registry;
mod settings;
mod state;

use std::pin::Pin;

use sqlx::PgPool;

pub use health::{Health, INVALID_CODE, LIMIT, Report, TIMEOUT, check};
pub use migrate::{Applied, Cause, Limits, MIGRATIONS_LOCK_NAMESPACE, Stopped};
pub use overview::{Known, Modules, Overview, State};
pub use registry::{MAX_ID_CHARS, ON_BY_DEFAULT, Reason, Registered, Registry, Rejected};
pub use settings::{Choice, REDACTED, Setting, SettingKind, visible};
pub use state::{Arrival, Changed, MODULES_LOCK_NAMESPACE, Refused};

const MAX_CODE_CHARS: usize = 100;

pub type HealthCheck<'a> = Pin<Box<dyn Future<Output = Health> + Send + 'a>>;

pub trait Module: Send + Sync + 'static {
    fn id(&self) -> &'static str;

    fn info(&self) -> Info;

    fn depends_on(&self) -> &'static [&'static str] {
        &[]
    }

    fn settings_schema(&self) -> &'static [Setting] {
        &[]
    }

    fn migrations(&self) -> &'static [Migration] {
        &[]
    }

    fn health<'a>(&'a self, pool: &'a PgPool) -> HealthCheck<'a>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub name: &'static str,
    pub explanation: Explanation,
    pub connections: &'static [Connection],
    pub enabled_by_default: bool,
}

impl Info {
    pub fn connects_outside(&self) -> bool {
        !self.connections.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Explanation {
    pub purpose: &'static str,
    pub data: &'static str,
    pub resources: &'static str,
    pub credentials: &'static str,
    pub on_disable: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub service: &'static str,
    pub destination: Destination,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Host(&'static str),
    Setting(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

fn is_code(text: &str) -> bool {
    text.len() <= MAX_CODE_CHARS
        && text
            .split('_')
            .all(|word| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase()))
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}
