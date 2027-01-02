// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use super::checksum::Checksum;
use super::disk::{Disk, Places};
use super::error::OcflError;
use super::hex::Hex;
use super::inventory::NewFile;
use super::path::ContentName;
use super::store_error::StoreError;
use super::watch::{Live, Step, Watch};

pub(super) const CONTENT: &str = "content";

#[derive(Debug)]
pub struct Draft {
    places: Places,
    folder: PathBuf,
    files: Vec<NewFile>,
    broken: bool,
}

impl Draft {
    pub(super) fn create<W: Watch>(places: &Places, watch: &mut W) -> Result<Self, StoreError> {
        let mut id = [0; 16];
        getrandom::fill(&mut id).map_err(|_| StoreError::Random)?;
        let draft = Self {
            places: places.clone(),
            folder: places.staging.join(Hex(&id).to_string()),
            files: Vec::new(),
            broken: false,
        };
        let mut disk = Disk::new(places, watch);
        disk.create_dir(&draft.folder)?;
        disk.watch().reached(Step::DraftCreated);
        Ok(draft)
    }

    pub fn add(&mut self, name: ContentName, content: impl Read) -> Result<Checksum, StoreError> {
        self.add_with(name, content, &mut Live)
    }

    pub(super) fn add_with<W: Watch>(
        &mut self,
        name: ContentName,
        content: impl Read,
        watch: &mut W,
    ) -> Result<Checksum, StoreError> {
        if self.files.iter().any(|file| file.name == name) {
            return Err(OcflError::DuplicatePath.into());
        }
        let result = self.receive(&name, content, watch);
        match &result {
            Ok(checksum) => self.files.push(NewFile {
                name,
                checksum: *checksum,
            }),
            Err(_) => self.broken = true,
        }
        result
    }

    fn receive<W: Watch>(
        &self,
        name: &ContentName,
        content: impl Read,
        watch: &mut W,
    ) -> Result<Checksum, StoreError> {
        let mut disk = Disk::new(&self.places, watch);
        let folder = self.folder.join(CONTENT);
        if disk.look(&folder)?.is_none() {
            disk.create_dir(&folder)?;
        }
        let path = folder.join(name.to_string());
        let mut file = disk.open_new(&path)?;
        let checksum = Checksum::copy(content, |bytes| {
            file.write_all(bytes)?;
            disk.watch().reached(Step::ContentPartial);
            Ok(())
        })?;
        drop(file);
        disk.flush(&path)?;
        disk.flush(&folder)?;
        disk.watch().reached(Step::ContentFlushed);
        Ok(checksum)
    }

    pub(super) fn folder(&self) -> &Path {
        &self.folder
    }

    pub(super) fn files(&self) -> Result<&[NewFile], StoreError> {
        if self.broken {
            Err(StoreError::BrokenDraft)
        } else {
            Ok(&self.files)
        }
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        let found = Disk::new(&self.places, &mut Live).look(&self.folder);
        if matches!(found, Ok(Some(_))) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }
}
