// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::marker::PhantomData;

use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::error::Category;

use super::checksum::Checksum;
use super::error::OcflError;
use super::inventory::{Inventory, Version};
use super::path::{ContentName, ContentPath, parse_version};
use super::timestamp::Timestamp;
use super::write::{ALGORITHM, KNOWN_ADDRESSES, TYPE, USER_NAME};
use super::{MAX_FILES, MAX_VERSIONS};

type Lists = Entries<List, MAX_FILES>;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawInventory {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    digest_algorithm: String,
    head: String,
    #[serde(default, deserialize_with = "present")]
    content_directory: Option<String>,
    #[serde(default, deserialize_with = "present")]
    fixity: Option<IgnoredAny>,
    manifest: Lists,
    versions: Entries<Object<RawVersion>, MAX_VERSIONS>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVersion {
    created: String,
    message: String,
    user: Object<RawUser>,
    state: Lists,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawUser {
    name: String,
    address: String,
}

pub(super) fn inventory(bytes: &[u8], id: &str) -> Result<Inventory, OcflError> {
    let Object(raw) = serde_json::from_slice::<Object<RawInventory>>(bytes).map_err(|error| {
        match error.classify() {
            Category::Data => OcflError::InvalidStructure,
            Category::Io | Category::Syntax | Category::Eof => OcflError::InvalidJson,
        }
    })?;
    if raw.id != id {
        return Err(OcflError::WrongId);
    }
    if raw.kind != TYPE {
        return Err(OcflError::UnsupportedType);
    }
    if raw.digest_algorithm != ALGORITHM {
        return Err(OcflError::UnsupportedAlgorithm);
    }
    if raw.content_directory.is_some_and(|name| name != "content") {
        return Err(OcflError::UnsupportedContentDirectory);
    }
    if raw.fixity.is_some() {
        return Err(OcflError::UnsupportedFixity);
    }

    let versions = numbered(raw.versions)?;
    let mut inventory = Inventory {
        id: raw.id,
        content: BTreeMap::new(),
        versions: BTreeMap::new(),
    };
    let head = versions.last_key_value().map(|(number, _)| *number);
    if parse_version(&raw.head) != head {
        return Err(OcflError::WrongHead);
    }
    for (checksum, paths) in by_checksum(raw.manifest)? {
        for path in paths {
            let path = ContentPath::parse(&path)
                .filter(|path| Some(path.version) <= head)
                .ok_or(OcflError::InvalidContentPath)?;
            inventory.store(path.name, path.version, checksum)?;
        }
    }

    let mut messages = BTreeMap::new();
    for (number, raw) in versions {
        let Object(user) = raw.user;
        if user.name != USER_NAME || !KNOWN_ADDRESSES.contains(&user.address.as_str()) {
            return Err(OcflError::InvalidUser);
        }
        let version = Version {
            created: Timestamp::parse(&raw.created)?,
            files: state(&inventory, number, raw.state)?,
        };
        inventory.versions.insert(number, version);
        messages.insert(number, raw.message);
    }
    if !every_content_is_used(&inventory) {
        return Err(OcflError::UnusedContent);
    }
    if any_file_comes_back(&inventory) {
        return Err(OcflError::RestoredFile);
    }
    for (number, message) in messages {
        let expected = inventory.message(number).ok_or(OcflError::EmptyChange)?;
        if message != expected {
            return Err(OcflError::InvalidMessage);
        }
    }
    Ok(inventory)
}

fn numbered(
    raw: Entries<Object<RawVersion>, MAX_VERSIONS>,
) -> Result<BTreeMap<u32, RawVersion>, OcflError> {
    if raw.over_limit {
        return Err(OcflError::TooManyVersions);
    }
    let mut versions = BTreeMap::new();
    for (name, Object(version)) in raw.items {
        let number = parse_version(&name).ok_or(OcflError::InvalidVersionName)?;
        if versions.insert(number, version).is_some() {
            return Err(OcflError::DuplicateKey);
        }
    }
    if versions.is_empty() || (1..).zip(versions.keys()).any(|(next, key)| next != *key) {
        return Err(OcflError::MissingVersion);
    }
    Ok(versions)
}

fn by_checksum(raw: Lists) -> Result<BTreeMap<Checksum, Vec<String>>, OcflError> {
    if raw.over_limit {
        return Err(OcflError::TooManyFiles);
    }
    let mut lists = BTreeMap::new();
    for (checksum, list) in raw.items {
        let Entry::Vacant(entry) = lists.entry(Checksum::parse(&checksum)?) else {
            return Err(OcflError::DuplicateKey);
        };
        if list.over_limit {
            return Err(OcflError::TooManyFiles);
        }
        if list.items.is_empty() {
            return Err(OcflError::EmptyList);
        }
        entry.insert(list.items);
    }
    Ok(lists)
}

fn state(
    inventory: &Inventory,
    number: u32,
    raw: Lists,
) -> Result<BTreeSet<ContentName>, OcflError> {
    let mut files = BTreeSet::new();
    for (checksum, names) in by_checksum(raw)? {
        for name in names {
            let name = ContentName::parse(&name).ok_or(OcflError::InvalidLogicalPath)?;
            let stored = inventory
                .content
                .get(&name)
                .is_some_and(|stored| stored.checksum == checksum && stored.version <= number);
            if !stored {
                return Err(OcflError::MissingContent);
            }
            if !files.insert(name) {
                return Err(OcflError::DuplicatePath);
            }
        }
    }
    Ok(files)
}

fn every_content_is_used(inventory: &Inventory) -> bool {
    inventory.content.iter().all(|(name, stored)| {
        inventory
            .versions
            .get(&stored.version)
            .is_some_and(|version| version.files.contains(name))
    })
}

fn any_file_comes_back(inventory: &Inventory) -> bool {
    let versions = &inventory.versions;
    versions
        .values()
        .zip(versions.iter().skip(1))
        .any(|(previous, (number, version))| {
            version.files.difference(&previous.files).any(|name| {
                inventory
                    .content
                    .get(name)
                    .is_none_or(|stored| stored.version != *number)
            })
        })
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }

        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

struct Entries<T, const MAX: usize> {
    items: Vec<(String, T)>,
    over_limit: bool,
}

impl<'de, T: Deserialize<'de>, const MAX: usize> Deserialize<'de> for Entries<T, MAX> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EntriesVisitor<T, const MAX: usize>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>, const MAX: usize> Visitor<'de> for EntriesVisitor<T, MAX> {
            type Value = Entries<T, MAX>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while items.len() < MAX {
                    let Some(entry) = map.next_entry()? else {
                        break;
                    };
                    items.push(entry);
                }
                let mut over_limit = false;
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {
                    over_limit = true;
                }
                Ok(Entries { items, over_limit })
            }
        }

        deserializer.deserialize_map(EntriesVisitor(PhantomData))
    }
}

struct List {
    items: Vec<String>,
    over_limit: bool,
}

impl<'de> Deserialize<'de> for List {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ListVisitor;

        impl<'de> Visitor<'de> for ListVisitor {
            type Value = List;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while items.len() < MAX_FILES {
                    let Some(item) = list.next_element()? else {
                        break;
                    };
                    items.push(item);
                }
                let mut over_limit = false;
                while list.next_element::<IgnoredAny>()?.is_some() {
                    over_limit = true;
                }
                Ok(List { items, over_limit })
            }
        }

        deserializer.deserialize_seq(ListVisitor)
    }
}
