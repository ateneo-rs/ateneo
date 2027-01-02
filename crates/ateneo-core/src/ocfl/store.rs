// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};

use super::disk::{Disk, Places};
use super::draft::{CONTENT, Draft};
use super::error::OcflError;
use super::inventory::{Change, Inventory, NewFile};
use super::layout::object_path;
use super::object::Stored;
use super::path::{ContentName, ContentPath};
use super::store_error::StoreError;
use super::timestamp::Timestamp;
use super::watch::{Live, Step, Watch};
use super::{object, root};

const NEW_ROOT: &str = "root";

#[derive(Debug, Clone)]
pub struct Store {
    places: Places,
}

#[derive(Debug)]
pub struct StoreLock {
    file: File,
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub id: String,
    pub known_head: u32,
    pub created: Timestamp,
    pub current: Vec<ContentName>,
    pub remove: Vec<ContentName>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub head: u32,
    pub added: Vec<ContentPath>,
    pub removed: Vec<(ContentName, u32)>,
}

impl Store {
    pub fn create(places: &Places) -> Result<Self, StoreError> {
        let store = Self {
            places: places.resolve()?,
        };
        let places = &store.places;
        let _lock = store.lock()?;
        let draft = store.draft()?;
        let mut live = Live;
        let mut disk = Disk::new(places, &mut live);
        if disk.look(&places.root)?.is_some() {
            return Err(StoreError::StoreExists);
        }
        let built = draft.folder().join(NEW_ROOT);
        root::build(&mut disk, &built)?;
        disk.flush_tree(&built)?;
        disk.rename(&built, &places.root)?;
        disk.flush_parent(&places.root)?;
        disk.flush(draft.folder())?;
        drop(draft);
        Ok(store)
    }

    pub fn open(places: &Places) -> Result<Self, StoreError> {
        let places = places.resolve()?;
        let mut live = Live;
        let mut disk = Disk::new(&places, &mut live);
        let root = disk.look(&places.root)?.ok_or(StoreError::StoreNotFound)?;
        let staging = disk
            .look(&places.staging)?
            .ok_or(StoreError::StoreNotFound)?;
        same_disk(&root, &staging)?;
        root::check(&mut disk, &places.root)?;
        Ok(Self { places })
    }

    pub fn draft(&self) -> Result<Draft, StoreError> {
        self.draft_with(&mut Live)
    }

    pub fn lock(&self) -> Result<StoreLock, StoreError> {
        self.lock_with(&mut Live)
    }

    pub fn write(
        &self,
        lock: StoreLock,
        draft: Draft,
        request: &Request,
    ) -> Result<Placed, StoreError> {
        self.write_with(lock, draft, request, &mut Live)
    }

    fn draft_with<W: Watch>(&self, watch: &mut W) -> Result<Draft, StoreError> {
        Draft::create(&self.places, watch)
    }

    fn lock_with<W: Watch>(&self, watch: &mut W) -> Result<StoreLock, StoreError> {
        let file = Disk::new(&self.places, watch).lock()?;
        Ok(StoreLock { file })
    }

    fn write_with<W: Watch>(
        &self,
        lock: StoreLock,
        draft: Draft,
        request: &Request,
        watch: &mut W,
    ) -> Result<Placed, StoreError> {
        let mut disk = Disk::new(&self.places, watch);
        let result = self.place(&mut disk, &draft, request);
        drop(draft);
        drop(lock);
        result
    }

    fn place<W: Watch>(
        &self,
        disk: &mut Disk<'_, W>,
        draft: &Draft,
        request: &Request,
    ) -> Result<Placed, StoreError> {
        let files = draft.files()?;
        let relative = PathBuf::from(object_path(&request.id));
        let target = self.places.root.join(&relative);
        let latest = object::latest(disk, &target, &request.id, draft.folder())?;
        let unwanted = unwanted(latest.as_ref(), request)?;

        if let Some(latest) = &latest
            && files.is_empty()
            && unwanted.is_empty()
            && !request.remove.is_empty()
        {
            return placed(latest, &[], &request.remove);
        }

        let change = Change {
            created: request.created,
            add: files.to_vec(),
            remove: unwanted,
        };
        let next = match &latest {
            Some(latest) => latest.next(change)?,
            None => Inventory::first(&request.id, change)?,
        };
        let written = Stored::from(next.write()?);
        let version = format!("v{}", next.head());
        if latest.is_some() {
            build_version(disk, draft, draft.folder(), &version, &written)?;
            move_version(disk, draft.folder(), &target, &version)?;
            object::replace_inventory(disk, &target, &written, draft.folder())?;
        } else {
            build_object(disk, draft, &relative, &version, &written)?;
            self.move_object(disk, draft.folder(), &relative)?;
        }

        check_written(disk, &target, &version, &written, files)?;
        disk.watch().reached(Step::Verified);
        placed(&next, files, &request.remove)
    }

    fn move_object<W: Watch>(
        &self,
        disk: &mut Disk<'_, W>,
        staging: &Path,
        relative: &Path,
    ) -> Result<(), StoreError> {
        let mut from = staging.to_path_buf();
        let mut to = self.places.root.clone();
        for part in relative.components() {
            from.push(part);
            to.push(part);
            if disk.look(&to)?.is_none() {
                break;
            }
        }
        disk.flush_tree(&from)?;
        disk.flush(staging)?;
        disk.watch().reached(Step::VersionFlushed);
        disk.rename(&from, &to)?;
        disk.flush_parent(&to)?;
        disk.flush_parent(&from)?;
        disk.watch().reached(Step::VersionMoved);
        Ok(())
    }
}

fn unwanted(latest: Option<&Inventory>, request: &Request) -> Result<Vec<ContentName>, StoreError> {
    let head = latest.map_or(0, Inventory::head);
    if latest.is_none() && (request.known_head > 0 || !request.current.is_empty()) {
        return Err(StoreError::MissingObject);
    }
    if head < request.known_head {
        return Err(StoreError::OlderObject);
    }
    let mut keep: BTreeSet<&ContentName> = request.current.iter().collect();
    for name in &request.remove {
        if !keep.remove(name) {
            return Err(OcflError::UnknownFile.into());
        }
    }
    let Some(latest) = latest else {
        return Ok(Vec::new());
    };
    let on_disk: BTreeSet<&ContentName> = latest.current().collect();
    if let Some(name) = keep.difference(&on_disk).next() {
        return Err(match latest.removed_in(name) {
            Some(_) => StoreError::RemovedFile,
            None => StoreError::MissingFile,
        });
    }
    Ok(on_disk.difference(&keep).copied().cloned().collect())
}

fn build_object<W: Watch>(
    disk: &mut Disk<'_, W>,
    draft: &Draft,
    relative: &Path,
    version: &str,
    written: &Stored,
) -> Result<(), StoreError> {
    let mut folder = draft.folder().to_path_buf();
    for part in relative.components() {
        folder.push(part);
        disk.create_dir(&folder)?;
    }
    object::declare(disk, &folder)?;
    object::write_inventory(disk, &folder, written)?;
    build_version(disk, draft, &folder, version, written)
}

fn build_version<W: Watch>(
    disk: &mut Disk<'_, W>,
    draft: &Draft,
    folder: &Path,
    version: &str,
    written: &Stored,
) -> Result<(), StoreError> {
    let folder = folder.join(version);
    disk.create_dir(&folder)?;
    if !draft.files()?.is_empty() {
        disk.rename(&draft.folder().join(CONTENT), &folder.join(CONTENT))?;
    }
    object::write_inventory(disk, &folder, written)?;
    disk.watch().reached(Step::VersionBuilt);
    Ok(())
}

fn move_version<W: Watch>(
    disk: &mut Disk<'_, W>,
    staging: &Path,
    target: &Path,
    version: &str,
) -> Result<(), StoreError> {
    let built = staging.join(version);
    disk.flush_tree(&built)?;
    disk.flush(staging)?;
    disk.watch().reached(Step::VersionFlushed);
    disk.rename(&built, &target.join(version))?;
    disk.flush(target)?;
    disk.flush(staging)?;
    disk.watch().reached(Step::VersionMoved);
    Ok(())
}

fn check_written<W: Watch>(
    disk: &mut Disk<'_, W>,
    target: &Path,
    version: &str,
    written: &Stored,
    files: &[NewFile],
) -> Result<(), StoreError> {
    let folder = target.join(version);
    let mut same = object::read_inventory(disk, target)? == *written
        && object::read_inventory(disk, &folder)? == *written;
    for file in files {
        let path = folder.join(CONTENT).join(file.name.to_string());
        same &= disk.checksum(&path)? == Some(file.checksum);
    }
    if same {
        Ok(())
    } else {
        Err(StoreError::ChangedContent)
    }
}

fn placed(
    inventory: &Inventory,
    files: &[NewFile],
    remove: &[ContentName],
) -> Result<Placed, StoreError> {
    let head = inventory.head();
    let added = files
        .iter()
        .map(|file| ContentPath {
            version: head,
            name: file.name.clone(),
        })
        .collect();
    let removed = remove
        .iter()
        .map(|name| Some((name.clone(), inventory.removed_in(name)?)))
        .collect::<Option<_>>()
        .ok_or(StoreError::DamagedObject)?;
    Ok(Placed {
        head,
        added,
        removed,
    })
}

#[cfg(unix)]
fn same_disk(root: &std::fs::Metadata, staging: &std::fs::Metadata) -> Result<(), StoreError> {
    use std::os::unix::fs::MetadataExt;

    if root.dev() == staging.dev() {
        Ok(())
    } else {
        Err(StoreError::DifferentDisk(None))
    }
}

#[cfg(windows)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "on Windows another disk can only appear through a link, already rejected"
)]
fn same_disk(_root: &std::fs::Metadata, _staging: &std::fs::Metadata) -> Result<(), StoreError> {
    Ok(())
}
