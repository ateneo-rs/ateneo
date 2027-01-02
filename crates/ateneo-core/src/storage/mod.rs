// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

mod error;
mod folder;
mod write;

use std::path::Path;

use sqlx::postgres::PgConnection;
use sqlx::types::Uuid;
use sqlx::{Postgres, Transaction};

use crate::ocfl::{ContentName, Draft, Placed, Store};

pub use error::StorageError;

const HAS_OBJECTS_SQL: &str = "SELECT EXISTS (SELECT 1 FROM storage_objects)";

#[derive(Debug, Clone)]
pub struct Storage {
    store: Store,
}

impl Storage {
    pub async fn open(conn: &mut PgConnection, data_dir: &Path) -> Result<Self, StorageError> {
        let has_objects = sqlx::query_scalar(HAS_OBJECTS_SQL).fetch_one(conn).await?;
        let data_dir = data_dir.to_path_buf();
        let store = blocking(move || folder::open(&data_dir, has_objects)).await?;
        Ok(Self { store })
    }

    pub fn draft(&self) -> Result<Draft, StorageError> {
        Ok(self.store.draft()?)
    }

    pub async fn write(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        object: Uuid,
        draft: Draft,
        remove: Vec<ContentName>,
    ) -> Result<Placed, StorageError> {
        write::write(&self.store, tx, object, draft, remove).await
    }
}

async fn blocking<T: Send + 'static>(
    action: impl FnOnce() -> Result<T, StorageError> + Send + 'static,
) -> Result<T, StorageError> {
    tokio::task::spawn_blocking(action)
        .await
        .map_err(|_| StorageError::Task)?
}
