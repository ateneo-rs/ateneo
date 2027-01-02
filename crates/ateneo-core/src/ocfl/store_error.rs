// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;
use std::io::{self, ErrorKind};

use super::error::OcflError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreError {
    Inventory(OcflError),
    Busy(Option<i32>),
    NoSpace(Option<i32>),
    NoPermission(Option<i32>),
    DifferentDisk(Option<i32>),
    Disk(Option<i32>),
    Random,
    Locked,
    LinkInPath,
    StoreNotFound,
    StoreExists,
    UnsupportedStore,
    BrokenDraft,
    DamagedObject,
    MissingObject,
    OlderObject,
    MissingFile,
    RemovedFile,
    ChangedContent,
}

impl StoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Inventory(err) => err.code(),
            Self::Busy(_) => "busy",
            Self::NoSpace(_) => "no_space",
            Self::NoPermission(_) => "no_permission",
            Self::DifferentDisk(_) => "different_disk",
            Self::Disk(_) => "disk_failed",
            Self::Random => "random_failed",
            Self::Locked => "store_locked",
            Self::LinkInPath => "link_in_path",
            Self::StoreNotFound => "store_not_found",
            Self::StoreExists => "store_exists",
            Self::UnsupportedStore => "unsupported_store",
            Self::BrokenDraft => "broken_draft",
            Self::DamagedObject => "damaged_object",
            Self::MissingObject => "missing_object",
            Self::OlderObject => "older_object",
            Self::MissingFile => "missing_file",
            Self::RemovedFile => "removed_file",
            Self::ChangedContent => "changed_content",
        }
    }

    pub fn os_code(&self) -> Option<i32> {
        match self {
            Self::Busy(code)
            | Self::NoSpace(code)
            | Self::NoPermission(code)
            | Self::DifferentDisk(code)
            | Self::Disk(code) => *code,
            _ => None,
        }
    }
}

impl From<OcflError> for StoreError {
    fn from(err: OcflError) -> Self {
        Self::Inventory(err)
    }
}

impl From<io::Error> for StoreError {
    fn from(err: io::Error) -> Self {
        let code = err.raw_os_error();
        match err.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::NoSpace(code),
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Self::NoPermission(code),
            ErrorKind::CrossesDevices => Self::DifferentDisk(code),
            _ => Self::Disk(code),
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for StoreError {}
