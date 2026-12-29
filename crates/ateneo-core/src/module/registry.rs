// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::BTreeSet;
use std::sync::Arc;

use super::settings::{SettingKind, is_valid_schema};
use super::{Connection, Destination, Info, Migration, Module, Setting, is_blank, migrate};

pub const MAX_ID_CHARS: usize = 20;
pub const ON_BY_DEFAULT: [&str; 2] = ["stats", "ocr"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    InvalidId,
    DuplicateId,
    MissingText,
    InvalidSettings,
    InvalidConnection,
    InvalidMigrations,
    MissingDependency,
    DependencyCycle,
    DefaultNotAllowed,
    DefaultConnectsOutside,
    DefaultNeedsDisabled,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidId => "invalid_id",
            Self::DuplicateId => "duplicate_id",
            Self::MissingText => "missing_text",
            Self::InvalidSettings => "invalid_settings",
            Self::InvalidConnection => "invalid_connection",
            Self::InvalidMigrations => "invalid_migrations",
            Self::MissingDependency => "missing_dependency",
            Self::DependencyCycle => "dependency_cycle",
            Self::DefaultNotAllowed => "default_not_allowed",
            Self::DefaultConnectsOutside => "default_connects_outside",
            Self::DefaultNeedsDisabled => "default_needs_disabled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{}: {}", reason.as_str(), module.unwrap_or("?"))]
pub struct Rejected {
    pub module: Option<&'static str>,
    pub reason: Reason,
}

pub struct Registered {
    pub id: &'static str,
    pub info: Info,
    pub depends_on: &'static [&'static str],
    pub settings: &'static [Setting],
    pub migrations: &'static [Migration],
    pub(super) module: Arc<dyn Module>,
}

impl Registered {
    fn new(module: Arc<dyn Module>) -> Self {
        Self {
            id: module.id(),
            info: module.info(),
            depends_on: module.depends_on(),
            settings: module.settings_schema(),
            migrations: module.migrations(),
            module,
        }
    }

    fn rejected(&self, reason: Reason) -> Rejected {
        Rejected {
            module: Some(self.id),
            reason,
        }
    }

    fn check(&self, all: &[Self]) -> Result<(), Reason> {
        if !has_every_text(&self.info) {
            return Err(Reason::MissingText);
        }
        if !is_valid_schema(self.settings) {
            return Err(Reason::InvalidSettings);
        }
        if !self
            .info
            .connections
            .iter()
            .all(|connection| is_valid_connection(connection, self.settings))
        {
            return Err(Reason::InvalidConnection);
        }
        if !migrate::are_valid(self.migrations) {
            return Err(Reason::InvalidMigrations);
        }
        let needed: Vec<&Self> = all
            .iter()
            .filter(|module| self.depends_on.contains(&module.id))
            .collect();
        if !self
            .depends_on
            .iter()
            .all(|id| needed.iter().any(|module| module.id == *id))
        {
            return Err(Reason::MissingDependency);
        }
        if self.info.enabled_by_default {
            if !ON_BY_DEFAULT.contains(&self.id) {
                return Err(Reason::DefaultNotAllowed);
            }
            if self.info.connects_outside() {
                return Err(Reason::DefaultConnectsOutside);
            }
            if !needed.iter().all(|module| module.info.enabled_by_default) {
                return Err(Reason::DefaultNeedsDisabled);
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Registry {
    modules: Vec<Registered>,
}

impl Registry {
    pub fn new(modules: Vec<Arc<dyn Module>>) -> Result<Self, Rejected> {
        let mut waiting: Vec<Registered> = modules.into_iter().map(Registered::new).collect();
        if !waiting.iter().all(|module| is_valid_id(module.id)) {
            return Err(Rejected {
                module: None,
                reason: Reason::InvalidId,
            });
        }
        let mut ids = BTreeSet::new();
        if let Some(repeated) = waiting.iter().find(|module| !ids.insert(module.id)) {
            return Err(repeated.rejected(Reason::DuplicateId));
        }
        for module in &waiting {
            module
                .check(&waiting)
                .map_err(|reason| module.rejected(reason))?;
        }

        let mut modules: Vec<Registered> = Vec::with_capacity(waiting.len());
        while let Some(next) = waiting.iter().position(|module| {
            module
                .depends_on
                .iter()
                .all(|id| modules.iter().any(|ready| ready.id == *id))
        }) {
            modules.push(waiting.remove(next));
        }
        match in_cycle(&waiting) {
            Some(module) => Err(module.rejected(Reason::DependencyCycle)),
            None => Ok(Self { modules }),
        }
    }

    pub fn modules(&self) -> &[Registered] {
        &self.modules
    }

    pub fn get(&self, id: &str) -> Option<&Registered> {
        self.modules.iter().find(|module| module.id == id)
    }
}

fn is_valid_id(id: &str) -> bool {
    (1..=MAX_ID_CHARS).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_lowercase())
}

fn has_every_text(info: &Info) -> bool {
    let text = &info.explanation;
    ![
        info.name,
        text.purpose,
        text.data,
        text.resources,
        text.credentials,
        text.on_disable,
    ]
    .into_iter()
    .any(is_blank)
}

fn is_valid_connection(connection: &Connection, settings: &[Setting]) -> bool {
    !is_blank(connection.service)
        && match connection.destination {
            Destination::Host(host) => is_host(host),
            Destination::Setting(key) => settings.iter().any(|setting| {
                setting.key == key && matches!(setting.kind, SettingKind::Text { .. })
            }),
        }
}

fn is_host(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
}

fn in_cycle(waiting: &[Registered]) -> Option<&Registered> {
    let mut current = waiting.first()?;
    for _ in waiting {
        current = current
            .depends_on
            .iter()
            .find_map(|id| waiting.iter().find(|module| module.id == *id))?;
    }
    Some(current)
}
