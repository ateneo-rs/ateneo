// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;

use super::error::OcflError;
use super::hex::{self, Hex};

const MAX_EXTENSION: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContentName {
    id: [u8; 16],
    extension: String,
}

impl ContentName {
    pub fn new(id: [u8; 16], extension: &str) -> Result<Self, OcflError> {
        let valid = (1..=MAX_EXTENSION).contains(&extension.len())
            && extension
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
        if !valid {
            return Err(OcflError::InvalidExtension);
        }
        Ok(Self {
            id,
            extension: extension.to_string(),
        })
    }

    pub(super) fn parse(text: &str) -> Option<Self> {
        let (id, extension) = text.split_once('.')?;
        Self::new(hex::decode(id)?, extension).ok()
    }
}

impl fmt::Display for ContentName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", Hex(&self.id), self.extension)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentPath {
    pub version: u32,
    pub name: ContentName,
}

impl ContentPath {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let (version, name) = text.split_once("/content/")?;
        Some(Self {
            version: parse_version(version)?,
            name: ContentName::parse(name)?,
        })
    }
}

impl fmt::Display for ContentPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}/content/{}", self.version, self.name)
    }
}

pub(super) fn parse_version(text: &str) -> Option<u32> {
    let number = text.strip_prefix('v')?;
    if number.starts_with('0') || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}
