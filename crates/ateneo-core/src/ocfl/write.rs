// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::BTreeMap;

use serde::{Serialize, Serializer};

use super::error::OcflError;
use super::inventory::Inventory;

pub(super) const TYPE: &str = "https://ocfl.io/1.1/spec/#inventory";
pub(super) const ALGORITHM: &str = "sha512";
pub(super) const USER_NAME: &str = "Ateneo";
pub(super) const USER_ADDRESS: &str = "https://github.com/ateneo-rs/ateneo";
pub(super) const KNOWN_ADDRESSES: &[&str] = &[USER_ADDRESS];

type Lists = BTreeMap<String, Vec<String>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Root<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    digest_algorithm: &'static str,
    head: String,
    manifest: Lists,
    #[serde(serialize_with = "by_number")]
    versions: BTreeMap<u32, Version>,
}

#[derive(Serialize)]
struct Version {
    created: String,
    message: &'static str,
    user: User,
    state: Lists,
}

#[derive(Serialize)]
struct User {
    name: &'static str,
    address: &'static str,
}

pub(super) fn inventory(inventory: &Inventory) -> Result<Vec<u8>, OcflError> {
    let mut manifest = Lists::new();
    for (path, checksum) in inventory.content() {
        push(&mut manifest, checksum.to_string(), path.to_string());
    }

    let mut versions = BTreeMap::new();
    for (number, version) in &inventory.versions {
        let mut state = Lists::new();
        for name in &version.files {
            let stored = inventory
                .content
                .get(name)
                .ok_or(OcflError::MissingContent)?;
            push(&mut state, stored.checksum.to_string(), name.to_string());
        }
        let version = Version {
            created: version.created.to_string(),
            message: inventory.message(*number).ok_or(OcflError::EmptyChange)?,
            user: User {
                name: USER_NAME,
                address: USER_ADDRESS,
            },
            state,
        };
        versions.insert(*number, version);
    }

    let root = Root {
        id: &inventory.id,
        kind: TYPE,
        digest_algorithm: ALGORITHM,
        head: format!("v{}", inventory.head()),
        manifest,
        versions,
    };
    let mut bytes = serde_json::to_vec_pretty(&root).map_err(|_| OcflError::InvalidStructure)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn push(lists: &mut Lists, checksum: String, path: String) {
    lists.entry(checksum).or_default().push(path);
}

fn by_number<S: Serializer>(
    versions: &BTreeMap<u32, Version>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_map(
        versions
            .iter()
            .map(|(number, version)| (format!("v{number}"), version)),
    )
}
