// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use super::checksum::Checksum;
use super::error::OcflError;
use super::path::{ContentName, ContentPath};
use super::timestamp::Timestamp;
use super::{MAX_FILES, MAX_INVENTORY_BYTES, MAX_VERSIONS, read, sidecar, write};

const MAX_ID_BYTES: usize = 255;

#[derive(Debug, Clone)]
pub struct NewFile {
    pub name: ContentName,
    pub checksum: Checksum,
}

#[derive(Debug, Clone)]
pub struct Change {
    pub created: Timestamp,
    pub add: Vec<NewFile>,
    pub remove: Vec<ContentName>,
}

#[derive(Debug, Clone)]
pub struct Written {
    pub inventory: Vec<u8>,
    pub sidecar: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    pub(super) id: String,
    pub(super) content: BTreeMap<ContentName, Stored>,
    pub(super) versions: BTreeMap<u32, Version>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stored {
    pub(super) version: u32,
    pub(super) checksum: Checksum,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Version {
    pub(super) created: Timestamp,
    pub(super) files: BTreeSet<ContentName>,
}

impl Inventory {
    pub fn first(id: &str, change: Change) -> Result<Self, OcflError> {
        if !is_uri(id) {
            return Err(OcflError::InvalidId);
        }
        let empty = Self {
            id: id.to_string(),
            content: BTreeMap::new(),
            versions: BTreeMap::new(),
        };
        empty.next(change)
    }

    pub fn next(&self, change: Change) -> Result<Self, OcflError> {
        if change.add.is_empty() && change.remove.is_empty() {
            return Err(OcflError::EmptyChange);
        }
        if self.versions.len() >= MAX_VERSIONS {
            return Err(OcflError::TooManyVersions);
        }
        let mut next = self.clone();
        let version = self.head() + 1;
        let mut files = self
            .versions
            .get(&self.head())
            .map_or_default(|last| last.files.clone());
        for name in &change.remove {
            if !files.remove(name) {
                return Err(OcflError::UnknownFile);
            }
        }
        for file in change.add {
            files.insert(file.name.clone());
            next.store(file.name, version, file.checksum)?;
        }
        let created = change.created;
        next.versions.insert(version, Version { created, files });
        Ok(next)
    }

    pub fn read(inventory: &[u8], sidecar: &[u8], id: &str) -> Result<Self, OcflError> {
        if inventory.len() > MAX_INVENTORY_BYTES {
            return Err(OcflError::TooLarge);
        }
        sidecar::check(sidecar, inventory)?;
        read::inventory(inventory, id)
    }

    pub fn write(&self) -> Result<Written, OcflError> {
        let inventory = write::inventory(self)?;
        if inventory.len() > MAX_INVENTORY_BYTES {
            return Err(OcflError::TooLarge);
        }
        let sidecar = sidecar::text(&inventory);
        Ok(Written { inventory, sidecar })
    }

    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub fn head(&self) -> u32 {
        self.versions
            .last_key_value()
            .map_or(0, |(version, _)| *version)
    }

    pub fn content(&self) -> impl Iterator<Item = (ContentPath, &Checksum)> {
        self.content.iter().map(|(name, stored)| {
            let path = ContentPath {
                version: stored.version,
                name: name.clone(),
            };
            (path, &stored.checksum)
        })
    }

    pub fn current(&self) -> impl Iterator<Item = &ContentName> {
        self.versions
            .last_key_value()
            .into_iter()
            .flat_map(|(_, version)| &version.files)
    }

    pub fn removed_in(&self, name: &ContentName) -> Option<u32> {
        let added = self.content.get(name)?.version;
        self.versions
            .range(added..)
            .find(|(_, version)| !version.files.contains(name))
            .map(|(number, _)| *number)
    }

    pub(super) fn continues(&self, previous: &Self) -> bool {
        let head = previous.head();
        let content = self
            .content
            .iter()
            .filter(|(_, stored)| stored.version <= head);
        self.id == previous.id
            && self.versions.range(..=head).eq(&previous.versions)
            && content.eq(&previous.content)
    }

    pub(super) fn store(
        &mut self,
        name: ContentName,
        version: u32,
        checksum: Checksum,
    ) -> Result<(), OcflError> {
        let Entry::Vacant(entry) = self.content.entry(name) else {
            return Err(OcflError::DuplicatePath);
        };
        entry.insert(Stored { version, checksum });
        if self.content.len() > MAX_FILES {
            return Err(OcflError::TooManyFiles);
        }
        Ok(())
    }

    pub(super) fn message(&self, number: u32) -> Option<&'static str> {
        let version = self.versions.get(&number)?;
        let previous = number
            .checked_sub(1)
            .and_then(|number| self.versions.get(&number));
        let Some(previous) = previous else {
            return (!version.files.is_empty()).then_some("Create the object");
        };
        let added = version.files.iter().any(|name| {
            self.content
                .get(name)
                .is_some_and(|stored| stored.version == number)
        });
        let removed = !previous.files.is_subset(&version.files);
        match (added, removed) {
            (true, true) => Some("Add and remove files"),
            (true, false) => Some("Add files"),
            (false, true) => Some("Remove files"),
            (false, false) => None,
        }
    }
}

fn is_uri(id: &str) -> bool {
    let has_scheme = id
        .split_once(':')
        .is_some_and(|(scheme, rest)| !scheme.is_empty() && !rest.is_empty());
    has_scheme && id.len() <= MAX_ID_BYTES && id.bytes().all(|byte| byte.is_ascii_graphic())
}
