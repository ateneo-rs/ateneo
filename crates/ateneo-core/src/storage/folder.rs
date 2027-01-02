// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::path::Path;

use super::error::StorageError;
use crate::ocfl::{Places, Store, StoreError};

const ROOT: &str = "objetos";
const STAGING: &str = "temporal";
const LOCK: &str = "escritura.lock";
const LOST_AND_FOUND: &str = "lost+found";

pub(super) fn open(data_dir: &Path, has_objects: bool) -> Result<Store, StorageError> {
    let places = Places {
        root: data_dir.join(ROOT),
        staging: data_dir.join(STAGING),
        lock: data_dir.join(LOCK),
    };
    let names = names(data_dir).map_err(StoreError::from)?;
    let exists = names.is_some();
    let names = names.unwrap_or_default();
    if names.iter().any(|name| name == ROOT) {
        if !names.iter().any(|name| name == STAGING) {
            create(&places.staging)?;
            protect(&places.staging)?;
        }
        return Ok(Store::open(&places)?);
    }
    let ours = [STAGING, LOCK, LOST_AND_FOUND];
    if !names.iter().all(|name| ours.iter().any(|our| name == our)) {
        return Err(StorageError::ForeignContent);
    }
    if has_objects {
        return Err(StorageError::MissingStore);
    }

    if !exists {
        create(data_dir)?;
        protect(data_dir)?;
    }
    if !names.iter().any(|name| name == STAGING) {
        create(&places.staging)?;
    }
    protect(&places.staging)?;
    match Store::create(&places) {
        Ok(_) => protect(&places.root)?,
        Err(StoreError::StoreExists) => {}
        Err(err) => return Err(err.into()),
    }
    Ok(Store::open(&places)?)
}

fn names(folder: &Path) -> io::Result<Option<Vec<OsString>>> {
    match fs::read_dir(folder) {
        Ok(entries) => entries
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<_>>()
            .map(Some),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn create(folder: &Path) -> Result<(), StorageError> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;

        builder.mode(0o700);
    }
    Ok(builder.create(folder).map_err(StoreError::from)?)
}

#[cfg(windows)]
fn protect(folder: &Path) -> Result<(), StorageError> {
    crate::config::acl::protect_folder(folder)
        .map_err(|err| StorageError::Unprotected(err.raw_os_error()))
}

#[cfg(unix)]
fn protect(folder: &Path) -> Result<(), StorageError> {
    use std::os::unix::fs::PermissionsExt;

    let metadata = fs::symlink_metadata(folder).map_err(StoreError::from)?;
    if !metadata.is_dir() {
        return Err(StoreError::LinkInPath.into());
    }
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
        .map_err(|err| StorageError::Unprotected(err.raw_os_error()))
}
