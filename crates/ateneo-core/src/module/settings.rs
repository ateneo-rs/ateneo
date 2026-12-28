// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::{is_blank, is_code};

pub const REDACTED: &str = "[REDACTED]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: SettingKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    Switch {
        default: bool,
    },
    Number {
        default: i64,
        min: i64,
        max: i64,
    },
    Text {
        default: &'static str,
        max_chars: usize,
    },
    Choice {
        default: &'static str,
        options: &'static [Choice],
    },
    Secret,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub value: &'static str,
    pub label: &'static str,
}

impl Setting {
    pub fn is_secret(&self) -> bool {
        matches!(self.kind, SettingKind::Secret)
    }

    fn is_valid(&self) -> bool {
        is_code(self.key)
            && !is_blank(self.label)
            && !is_blank(self.help)
            && match self.kind {
                SettingKind::Switch { .. } | SettingKind::Secret => true,
                SettingKind::Number { default, min, max } => (min..=max).contains(&default),
                SettingKind::Text { default, max_chars } => default.chars().count() <= max_chars,
                SettingKind::Choice { default, options } => {
                    options
                        .iter()
                        .all(|option| is_code(option.value) && !is_blank(option.label))
                        && options.iter().any(|option| option.value == default)
                }
            }
    }
}

pub(super) fn is_valid_schema(schema: &[Setting]) -> bool {
    let mut keys = BTreeSet::new();
    schema
        .iter()
        .all(|setting| setting.is_valid() && keys.insert(setting.key))
}

pub fn visible(schema: &[Setting], values: &Map<String, Value>) -> Map<String, Value> {
    schema
        .iter()
        .filter_map(|setting| {
            let value = values.get(setting.key).filter(|value| !value.is_null())?;
            let shown = if setting.is_secret() {
                Value::from(REDACTED)
            } else {
                value.clone()
            };
            Some((setting.key.to_owned(), shown))
        })
        .collect()
}
