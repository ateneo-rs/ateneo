// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::slice::Iter;
use std::time::Duration;

use super::checksum::Checksum;
use super::error::OcflError;
use super::store_error::StoreError;
use super::watch::Watch;

pub(super) const WAITS: [Duration; 10] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(800),
    Duration::from_millis(1600),
    Duration::from_millis(2000),
    Duration::from_millis(2000),
    Duration::from_millis(2000),
    Duration::from_millis(850),
];

const LOCK_WAIT: Duration = Duration::from_millis(100);
const LOCK_ATTEMPTS: usize = 300;

#[derive(Debug, Clone)]
pub struct Places {
    pub root: PathBuf,
    pub staging: PathBuf,
    pub lock: PathBuf,
}

impl Places {
    pub(super) fn resolve(&self) -> Result<Self, StoreError> {
        Ok(Self {
            root: resolve(&self.root)?,
            staging: resolve(&self.staging)?,
            lock: resolve(&self.lock)?,
        })
    }
}

fn resolve(path: &Path) -> Result<PathBuf, StoreError> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(StoreError::StoreNotFound);
    };
    Ok(fs::canonicalize(parent)?.join(name))
}

pub(super) struct Disk<'a, W> {
    places: &'a Places,
    watch: &'a mut W,
    waits: Iter<'static, Duration>,
}

impl<'a, W: Watch> Disk<'a, W> {
    pub(super) fn new(places: &'a Places, watch: &'a mut W) -> Self {
        Self {
            places,
            watch,
            waits: WAITS.iter(),
        }
    }

    pub(super) fn watch(&mut self) -> &mut W {
        self.watch
    }

    pub(super) fn attempt<T>(
        &mut self,
        mut action: impl FnMut() -> io::Result<T>,
    ) -> Result<T, StoreError> {
        loop {
            let err = match action() {
                Ok(value) => return Ok(value),
                Err(err) => err,
            };
            let code = err.raw_os_error();
            if !is_busy(code) {
                return Err(err.into());
            }
            let Some(wait) = self.waits.next() else {
                return Err(StoreError::Busy(code));
            };
            self.watch.wait(*wait);
        }
    }

    pub(super) fn look(&mut self, path: &Path) -> Result<Option<Metadata>, StoreError> {
        let places = self.places;
        let base = [&places.root, &places.staging, &places.lock]
            .into_iter()
            .find(|base| path.starts_with(base))
            .ok_or(StoreError::LinkInPath)?;
        let rest = path
            .strip_prefix(base)
            .map_err(|_| StoreError::LinkInPath)?;
        let mut current = base.clone();
        let mut found = self.metadata(&current)?;
        for part in rest.components() {
            let Component::Normal(name) = part else {
                return Err(StoreError::LinkInPath);
            };
            if found.is_none() {
                return Ok(None);
            }
            current.push(name);
            found = self.metadata(&current)?;
        }
        Ok(found)
    }

    fn metadata(&mut self, path: &Path) -> Result<Option<Metadata>, StoreError> {
        let found = self.attempt(|| optional(fs::symlink_metadata(path)))?;
        if found
            .as_ref()
            .is_some_and(|metadata| metadata.file_type().is_symlink())
        {
            return Err(StoreError::LinkInPath);
        }
        Ok(found)
    }

    pub(super) fn read(
        &mut self,
        path: &Path,
        limit: usize,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        let Some(metadata) = self.look(path)? else {
            return Ok(None);
        };
        if !metadata.is_file() {
            return Err(StoreError::DamagedObject);
        }
        let most = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
        let bytes = self.attempt(|| {
            let mut bytes = Vec::new();
            File::open(path)?.take(most).read_to_end(&mut bytes)?;
            Ok(bytes)
        })?;
        if bytes.len() > limit {
            return Err(OcflError::TooLarge.into());
        }
        Ok(Some(bytes))
    }

    pub(super) fn checksum(&mut self, path: &Path) -> Result<Option<Checksum>, StoreError> {
        match self.look(path)? {
            Some(metadata) if metadata.is_file() => {
                self.attempt(|| Checksum::copy(File::open(path)?, |_| Ok(())).map(Some))
            }
            _ => Ok(None),
        }
    }

    pub(super) fn list(&mut self, path: &Path) -> Result<Vec<OsString>, StoreError> {
        self.look(path)?;
        self.attempt(|| {
            fs::read_dir(path)?
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect()
        })
    }

    pub(super) fn create_dir(&mut self, path: &Path) -> Result<(), StoreError> {
        self.look(path)?;
        self.attempt(|| private_dir().create(path))
    }

    pub(super) fn open_new(&mut self, path: &Path) -> Result<File, StoreError> {
        self.look(path)?;
        self.attempt(|| private_file().create_new(true).open(path))
    }

    pub(super) fn create_file(&mut self, path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
        self.open_new(path)?.write_all(bytes)?;
        self.flush(path)
    }

    pub(super) fn rename(&mut self, from: &Path, to: &Path) -> Result<(), StoreError> {
        self.look(from)?;
        self.look(to)?;
        self.watch.moving(from, to);
        self.attempt(|| fs::rename(from, to))
    }

    pub(super) fn flush(&mut self, path: &Path) -> Result<(), StoreError> {
        self.attempt(|| open_to_flush(path)?.sync_all())?;
        self.watch.flushed(path);
        Ok(())
    }

    pub(super) fn flush_parent(&mut self, path: &Path) -> Result<(), StoreError> {
        path.parent().map_or(Ok(()), |parent| self.flush(parent))
    }

    pub(super) fn flush_tree(&mut self, path: &Path) -> Result<(), StoreError> {
        if self.look(path)?.is_some_and(|metadata| metadata.is_dir()) {
            for name in self.list(path)? {
                self.flush_tree(&path.join(name))?;
            }
        }
        self.flush(path)
    }

    pub(super) fn lock(&mut self) -> Result<File, StoreError> {
        let path = &self.places.lock;
        self.look(path)?;
        let file = self.attempt(|| private_file().create(true).open(path))?;
        for _ in 0..LOCK_ATTEMPTS {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) => self.watch.wait(LOCK_WAIT),
                Err(TryLockError::Error(err)) => return Err(err.into()),
            }
        }
        Err(StoreError::Locked)
    }
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

#[cfg(windows)]
pub(super) fn is_busy(code: Option<i32>) -> bool {
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
    };

    code.is_some_and(|code| {
        [
            ERROR_ACCESS_DENIED,
            ERROR_SHARING_VIOLATION,
            ERROR_LOCK_VIOLATION,
        ]
        .contains(&code.cast_unsigned())
    })
}

#[cfg(unix)]
pub(super) fn is_busy(_code: Option<i32>) -> bool {
    false
}

#[cfg(windows)]
fn open_to_flush(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };

    OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(unix)]
fn open_to_flush(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(windows)]
fn private_dir() -> DirBuilder {
    DirBuilder::new()
}

#[cfg(unix)]
fn private_dir() -> DirBuilder {
    use std::os::unix::fs::DirBuilderExt;

    let mut builder = DirBuilder::new();
    builder.mode(0o700);
    builder
}

fn private_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        options.mode(0o600);
    }
    options
}
