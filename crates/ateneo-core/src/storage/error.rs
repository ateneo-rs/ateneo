// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;

use crate::ocfl::{OcflError, StoreError};

#[derive(Debug)]
pub enum StorageError {
    Database(sqlx::Error),
    Store(StoreError),
    MissingStore,
    ForeignContent,
    Unprotected(Option<i32>),
    InvalidRecord,
    Task,
}

impl StorageError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Database(_) => "database_failed",
            Self::Store(err) => err.code(),
            Self::MissingStore => "missing_store",
            Self::ForeignContent => "foreign_content",
            Self::Unprotected(_) => "unprotected_folder",
            Self::InvalidRecord => "invalid_record",
            Self::Task => "task_failed",
        }
    }

    pub fn os_code(&self) -> Option<i32> {
        match self {
            Self::Store(err) => err.os_code(),
            Self::Unprotected(code) => *code,
            _ => None,
        }
    }
}

impl From<sqlx::Error> for StorageError {
    fn from(err: sqlx::Error) -> Self {
        Self::Database(err)
    }
}

impl From<StoreError> for StorageError {
    fn from(err: StoreError) -> Self {
        Self::Store(err)
    }
}

impl From<OcflError> for StorageError {
    fn from(err: OcflError) -> Self {
        Self::Store(err.into())
    }
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for StorageError {}
