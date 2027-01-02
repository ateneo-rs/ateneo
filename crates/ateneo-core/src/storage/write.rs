// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::types::Uuid;
use sqlx::{Acquire, Postgres, Transaction};

use super::blocking;
use super::error::StorageError;
use crate::ocfl::{ContentName, ContentPath, Draft, OcflError, Placed, Request, Store, Timestamp};

const INSERT_SQL: &str =
    "INSERT INTO storage_objects (id, head) VALUES ($1, 1) ON CONFLICT (id) DO NOTHING";
const LOCK_SQL: &str = "SELECT head FROM storage_objects WHERE id = $1 FOR UPDATE";
const CURRENT_SQL: &str =
    "SELECT content_path FROM files WHERE object_id = $1 AND removed_in IS NULL";
const HEAD_SQL: &str = "UPDATE storage_objects SET head = $2 WHERE id = $1";

pub(super) async fn write(
    store: &Store,
    tx: &mut Transaction<'_, Postgres>,
    object: Uuid,
    draft: Draft,
    remove: Vec<ContentName>,
) -> Result<Placed, StorageError> {
    let mut tx = tx.begin().await?;
    let inserted = sqlx::query(INSERT_SQL)
        .bind(object)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    let head: i32 = sqlx::query_scalar(LOCK_SQL)
        .bind(object)
        .fetch_one(&mut *tx)
        .await?;
    let known_head = if inserted == 0 {
        u32::try_from(head).map_err(|_| StorageError::InvalidRecord)?
    } else {
        0
    };

    let lock = blocking({
        let store = store.clone();
        move || Ok(store.lock()?)
    })
    .await?;
    let paths: Vec<String> = sqlx::query_scalar(CURRENT_SQL)
        .bind(object)
        .fetch_all(&mut *tx)
        .await?;
    let current = paths
        .iter()
        .map(|path| Some(ContentPath::parse(path)?.name))
        .collect::<Option<_>>()
        .ok_or(StorageError::InvalidRecord)?;

    let request = Request {
        id: format!("urn:uuid:{object}"),
        known_head,
        created: now()?,
        current,
        remove,
    };
    let placed = blocking({
        let store = store.clone();
        move || Ok(store.write(lock, draft, &request)?)
    })
    .await?;
    let head = i32::try_from(placed.head).map_err(|_| StorageError::InvalidRecord)?;
    sqlx::query(HEAD_SQL)
        .bind(object)
        .bind(head)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(placed)
}

fn now() -> Result<Timestamp, StorageError> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_secs()).ok())
        .ok_or(OcflError::InvalidDate)?;
    Ok(Timestamp::from_unix(seconds)?)
}
