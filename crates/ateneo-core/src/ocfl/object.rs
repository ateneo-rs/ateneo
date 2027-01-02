// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;

use super::disk::Disk;
use super::inventory::{Inventory, Written};
use super::path::parse_version;
use super::store_error::StoreError;
use super::watch::{Step, Watch};
use super::{MAX_INVENTORY_BYTES, MAX_SIDECAR_BYTES, MAX_VERSIONS};

const DECLARATION_FILE: &str = "0=ocfl_object_1.1";
const DECLARATION: &[u8] = b"ocfl_object_1.1\n";
const INVENTORY_FILE: &str = "inventory.json";
const SIDECAR_FILE: &str = "inventory.json.sha512";

#[derive(PartialEq, Eq)]
pub(super) struct Stored {
    inventory: Vec<u8>,
    sidecar: Vec<u8>,
}

impl From<Written> for Stored {
    fn from(written: Written) -> Self {
        Self {
            inventory: written.inventory,
            sidecar: written.sidecar.into_bytes(),
        }
    }
}

pub(super) fn declare<W: Watch>(disk: &mut Disk<'_, W>, object: &Path) -> Result<(), StoreError> {
    disk.create_file(&object.join(DECLARATION_FILE), DECLARATION)
}

pub(super) fn write_inventory<W: Watch>(
    disk: &mut Disk<'_, W>,
    folder: &Path,
    stored: &Stored,
) -> Result<(), StoreError> {
    disk.create_file(&folder.join(INVENTORY_FILE), &stored.inventory)?;
    disk.create_file(&folder.join(SIDECAR_FILE), &stored.sidecar)
}

pub(super) fn read_inventory<W: Watch>(
    disk: &mut Disk<'_, W>,
    folder: &Path,
) -> Result<Stored, StoreError> {
    let inventory = read(disk, &folder.join(INVENTORY_FILE), MAX_INVENTORY_BYTES)?;
    let sidecar = read(disk, &folder.join(SIDECAR_FILE), MAX_SIDECAR_BYTES)?;
    Ok(Stored { inventory, sidecar })
}

pub(super) fn replace_inventory<W: Watch>(
    disk: &mut Disk<'_, W>,
    object: &Path,
    stored: &Stored,
    staging: &Path,
) -> Result<(), StoreError> {
    write_inventory(disk, staging, stored)?;
    disk.rename(&staging.join(INVENTORY_FILE), &object.join(INVENTORY_FILE))?;
    disk.watch().reached(Step::InventoryReplaced);
    disk.rename(&staging.join(SIDECAR_FILE), &object.join(SIDECAR_FILE))?;
    disk.flush(object)?;
    disk.watch().reached(Step::SidecarReplaced);
    Ok(())
}

pub(super) fn latest<W: Watch>(
    disk: &mut Disk<'_, W>,
    object: &Path,
    id: &str,
    staging: &Path,
) -> Result<Option<Inventory>, StoreError> {
    match disk.look(object)? {
        None => return Ok(None),
        Some(metadata) if !metadata.is_dir() => return Err(StoreError::DamagedObject),
        Some(_) => {}
    }
    if read(disk, &object.join(DECLARATION_FILE), DECLARATION.len())? != DECLARATION {
        return Err(StoreError::DamagedObject);
    }
    let head = last_version(disk, object)?;
    let last = read_inventory(disk, &object.join(format!("v{head}")))?;
    let inventory = parse(&last, id, head)?;
    let root = read_inventory(disk, object)?;
    if root != last {
        finish(disk, object, &inventory, &root, &last, staging)?;
    }
    Ok(Some(inventory))
}

fn finish<W: Watch>(
    disk: &mut Disk<'_, W>,
    object: &Path,
    inventory: &Inventory,
    root: &Stored,
    last: &Stored,
    staging: &Path,
) -> Result<(), StoreError> {
    let mut known_inventory = root.inventory == last.inventory;
    let mut known_sidecar = root.sidecar == last.sidecar;
    for number in (1..inventory.head()).rev() {
        let older = read_inventory(disk, &object.join(format!("v{number}")))?;
        known_inventory |= root.inventory == older.inventory;
        known_sidecar |= root.sidecar == older.sidecar;
        if known_inventory && known_sidecar {
            if !inventory.continues(&parse(&older, inventory.id(), number)?) {
                return Err(StoreError::DamagedObject);
            }
            check_content(disk, object, inventory, number)?;
            return replace_inventory(disk, object, last, staging);
        }
    }
    Err(StoreError::DamagedObject)
}

fn check_content<W: Watch>(
    disk: &mut Disk<'_, W>,
    object: &Path,
    inventory: &Inventory,
    after: u32,
) -> Result<(), StoreError> {
    for (path, checksum) in inventory.content() {
        if path.version > after && disk.checksum(&object.join(path.to_string()))? != Some(*checksum)
        {
            return Err(StoreError::DamagedObject);
        }
    }
    Ok(())
}

fn last_version<W: Watch>(disk: &mut Disk<'_, W>, object: &Path) -> Result<u32, StoreError> {
    let mut versions: Vec<u32> = disk
        .list(object)?
        .iter()
        .filter_map(|name| parse_version(name.to_str()?))
        .collect();
    versions.sort_unstable();
    let continuous = versions.iter().copied().eq((1..).take(versions.len()));
    match versions.last() {
        Some(last) if continuous && versions.len() <= MAX_VERSIONS => Ok(*last),
        _ => Err(StoreError::DamagedObject),
    }
}

fn parse(stored: &Stored, id: &str, head: u32) -> Result<Inventory, StoreError> {
    Inventory::read(&stored.inventory, &stored.sidecar, id)
        .ok()
        .filter(|inventory| inventory.head() == head)
        .ok_or(StoreError::DamagedObject)
}

fn read<W: Watch>(
    disk: &mut Disk<'_, W>,
    path: &Path,
    limit: usize,
) -> Result<Vec<u8>, StoreError> {
    match disk.read(path, limit) {
        Ok(Some(bytes)) => Ok(bytes),
        Ok(None) | Err(StoreError::Inventory(_)) => Err(StoreError::DamagedObject),
        Err(err) => Err(err),
    }
}
