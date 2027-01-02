// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;

use serde_json::{Value, json};

use super::disk::Disk;
use super::layout::{TUPLE_SIZE, TUPLES};
use super::store_error::StoreError;
use super::watch::Watch;

const DECLARATION_PREFIX: &str = "0=";
const DECLARATION: &str = "ocfl_1.1";
const LAYOUT_FILE: &str = "ocfl_layout.json";
const LAYOUT: &str = "0004-hashed-n-tuple-storage-layout";
const DESCRIPTION: &str = "Each object is stored under three folders of three characters, taken \
                           from the SHA-256 of its identifier.";
const EXTENSIONS: &str = "extensions";
const CONFIG_FILE: &str = "config.json";
const MAX_BYTES: usize = 4096;

pub(super) fn build<W: Watch>(disk: &mut Disk<'_, W>, folder: &Path) -> Result<(), StoreError> {
    disk.create_dir(folder)?;
    disk.create_file(
        &folder.join(format!("{DECLARATION_PREFIX}{DECLARATION}")),
        format!("{DECLARATION}\n").as_bytes(),
    )?;
    let layout = json!({ "extension": LAYOUT, "description": DESCRIPTION });
    disk.create_file(&folder.join(LAYOUT_FILE), &text(&layout))?;
    let extensions = folder.join(EXTENSIONS);
    disk.create_dir(&extensions)?;
    let extension = extensions.join(LAYOUT);
    disk.create_dir(&extension)?;
    disk.create_file(&extension.join(CONFIG_FILE), &text(&config()))
}

pub(super) fn check<W: Watch>(disk: &mut Disk<'_, W>, root: &Path) -> Result<(), StoreError> {
    let expected = format!("{DECLARATION_PREFIX}{DECLARATION}");
    let only_ours = disk
        .list(root)?
        .iter()
        .filter(|name| name.as_encoded_bytes().starts_with(b"0="))
        .all(|name| *name == *expected);
    let declaration = read(disk, &root.join(&expected))?;
    let layout = read(disk, &root.join(LAYOUT_FILE))?;
    let path = root.join(EXTENSIONS).join(LAYOUT).join(CONFIG_FILE);
    let found = read(disk, &path)?;

    let valid = only_ours
        && declaration == format!("{DECLARATION}\n").as_bytes()
        && json(&layout).is_some_and(|layout| layout.get("extension") == Some(&json!(LAYOUT)))
        && json(&found) == Some(config());
    if valid {
        Ok(())
    } else {
        Err(StoreError::UnsupportedStore)
    }
}

fn read<W: Watch>(disk: &mut Disk<'_, W>, path: &Path) -> Result<Vec<u8>, StoreError> {
    match disk.read(path, MAX_BYTES) {
        Ok(Some(bytes)) => Ok(bytes),
        Ok(None) | Err(StoreError::Inventory(_) | StoreError::DamagedObject) => {
            Err(StoreError::UnsupportedStore)
        }
        Err(err) => Err(err),
    }
}

fn config() -> Value {
    json!({
        "extensionName": LAYOUT,
        "digestAlgorithm": "sha256",
        "tupleSize": TUPLE_SIZE,
        "numberOfTuples": TUPLES,
        "shortObjectRoot": false
    })
}

fn text(value: &Value) -> Vec<u8> {
    format!("{value:#}\n").into_bytes()
}

fn json(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice(bytes).ok()
}
