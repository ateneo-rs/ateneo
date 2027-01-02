// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ateneo_core::config::{FileAccess, file_access};
use ateneo_core::ocfl::{ContentName, Inventory, Placed, object_path};
use ateneo_core::storage::{Storage, StorageError};
use sqlx::types::Uuid;
use sqlx::{PgPool, Postgres, Transaction};

const OBJECT: Uuid = Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0001);

struct Folder(PathBuf);

impl Folder {
    fn new(test: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("ateneo-storage-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn data(&self) -> PathBuf {
        self.0.join("datos")
    }

    fn inventory(&self) -> Inventory {
        let id = format!("urn:uuid:{OBJECT}");
        let object = self.data().join("objetos").join(object_path(&id));
        let inventory = fs::read(object.join("inventory.json")).unwrap();
        let sidecar = fs::read(object.join("inventory.json.sha512")).unwrap();
        Inventory::read(&inventory, &sidecar, &id).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn name(number: u32) -> ContentName {
    let mut id = [0xcd; 16];
    id[12..].copy_from_slice(&number.to_be_bytes());
    ContentName::new(id, "pdf").unwrap()
}

async fn open(pool: &PgPool, data: &Path) -> Result<Storage, StorageError> {
    let mut conn = pool.acquire().await.unwrap();
    Storage::open(&mut conn, data).await
}

async fn prepare(pool: &PgPool, folder: &Folder) -> Storage {
    ateneo_core::db::migrate(pool).await.unwrap();
    open(pool, &folder.data()).await.unwrap()
}

async fn write(
    storage: &Storage,
    tx: &mut Transaction<'_, Postgres>,
    add: &[u32],
    remove: &[u32],
) -> Result<Placed, StorageError> {
    let mut draft = storage.draft()?;
    let mut sums = Vec::new();
    for number in add {
        let content = format!("content {number}");
        sums.push(draft.add(name(*number), content.as_bytes())?);
    }
    let remove = remove.iter().copied().map(name).collect();
    let placed = storage.write(tx, OBJECT, draft, remove).await?;
    for (path, sum) in placed.added.iter().zip(sums) {
        sqlx::query(
            "INSERT INTO files (object_id, content_path, sha512, size_bytes, media_type, \
                 original_name, pages, active_content, added_in) \
             VALUES ($1, $2, $3, 9, 'application/pdf', 'tesis.pdf', 1, false, $4)",
        )
        .bind(OBJECT)
        .bind(path.to_string())
        .bind(sum.to_string())
        .bind(i32::try_from(path.version).unwrap())
        .execute(&mut **tx)
        .await?;
    }
    for (name, version) in &placed.removed {
        sqlx::query(
            "UPDATE files SET removed_in = $3 \
             WHERE object_id = $1 AND content_path LIKE '%/' || $2",
        )
        .bind(OBJECT)
        .bind(name.to_string())
        .bind(i32::try_from(*version).unwrap())
        .execute(&mut **tx)
        .await?;
    }
    Ok(placed)
}

async fn saved(pool: &PgPool, storage: &Storage, add: &[u32], remove: &[u32]) -> Placed {
    let mut tx = pool.begin().await.unwrap();
    let placed = write(storage, &mut tx, add, remove).await.unwrap();
    tx.commit().await.unwrap();
    placed
}

async fn lost(pool: &PgPool, storage: &Storage, add: &[u32], remove: &[u32]) -> Placed {
    let mut tx = pool.begin().await.unwrap();
    let placed = write(storage, &mut tx, add, remove).await.unwrap();
    tx.rollback().await.unwrap();
    placed
}

async fn head(pool: &PgPool) -> Option<i32> {
    sqlx::query_scalar("SELECT head FROM storage_objects WHERE id = $1")
        .bind(OBJECT)
        .fetch_optional(pool)
        .await
        .unwrap()
}

async fn assert_same_state(pool: &PgPool, folder: &Folder, expected: &[u32]) {
    let paths: Vec<String> = sqlx::query_scalar(
        "SELECT content_path FROM files WHERE object_id = $1 AND removed_in IS NULL",
    )
    .bind(OBJECT)
    .fetch_all(pool)
    .await
    .unwrap();
    let in_database: BTreeSet<_> = paths
        .iter()
        .map(|path| path.rsplit('/').next().unwrap().to_string())
        .collect();
    let inventory = folder.inventory();
    let on_disk: BTreeSet<_> = inventory.current().map(ToString::to_string).collect();
    let expected: BTreeSet<_> = expected
        .iter()
        .map(|number| name(*number).to_string())
        .collect();
    assert_eq!(in_database, expected);
    assert_eq!(on_disk, expected);
    assert_eq!(
        head(pool).await,
        Some(i32::try_from(inventory.head()).unwrap())
    );
}

#[sqlx::test(migrations = false)]
async fn the_folder_is_created_when_missing_or_empty(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    for case in ["missing", "empty", "leftovers"] {
        let folder = Folder::new(&format!("create-{case}"));
        if case != "missing" {
            fs::create_dir(folder.data()).unwrap();
        }
        if case == "leftovers" {
            fs::create_dir(folder.data().join("lost+found")).unwrap();
            fs::create_dir(folder.data().join("temporal")).unwrap();
            fs::write(folder.data().join("escritura.lock"), "").unwrap();
        }
        open(&pool, &folder.data()).await.unwrap();
        assert!(folder.data().join("objetos/0=ocfl_1.1").is_file(), "{case}");
        open(&pool, &folder.data()).await.unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn a_missing_folder_is_an_error_when_there_are_objects(pool: PgPool) {
    let folder = Folder::new("missing-disk");
    let storage = prepare(&pool, &folder).await;
    saved(&pool, &storage, &[1], &[]).await;
    fs::remove_dir_all(folder.data()).unwrap();

    let error = open(&pool, &folder.data()).await.unwrap_err();
    assert_eq!(error.code(), "missing_store");
    assert!(!folder.data().exists());

    fs::create_dir(folder.data()).unwrap();
    let error = open(&pool, &folder.data()).await.unwrap_err();
    assert_eq!(error.code(), "missing_store");
    assert_eq!(fs::read_dir(folder.data()).unwrap().count(), 0);
}

#[sqlx::test(migrations = false)]
async fn a_folder_with_other_content_is_not_touched(pool: PgPool) {
    ateneo_core::db::migrate(&pool).await.unwrap();
    let folder = Folder::new("foreign");
    fs::create_dir(folder.data()).unwrap();
    fs::write(folder.data().join("foto.jpg"), "x").unwrap();
    let before = file_access(&folder.data()).unwrap();

    let error = open(&pool, &folder.data()).await.unwrap_err();

    assert_eq!(error.code(), "foreign_content");
    assert_eq!(fs::read_dir(folder.data()).unwrap().count(), 1);
    assert_eq!(file_access(&folder.data()).unwrap(), before);
}

#[sqlx::test(migrations = false)]
async fn an_unknown_root_is_not_opened(pool: PgPool) {
    let folder = Folder::new("unknown-root");
    prepare(&pool, &folder).await;
    fs::write(folder.data().join("objetos/0=ocfl_1.1"), "ocfl_1.0\n").unwrap();
    let error = open(&pool, &folder.data()).await.unwrap_err();
    assert_eq!(error.code(), "unsupported_store");
}

#[sqlx::test(migrations = false)]
async fn a_deleted_staging_folder_is_created_again(pool: PgPool) {
    let folder = Folder::new("staging");
    prepare(&pool, &folder).await;
    fs::remove_dir(folder.data().join("temporal")).unwrap();
    let storage = open(&pool, &folder.data()).await.unwrap();
    saved(&pool, &storage, &[1], &[]).await;
    assert_same_state(&pool, &folder, &[1]).await;
}

fn assert_private(path: &Path) {
    assert_eq!(
        file_access(path).unwrap(),
        Some(FileAccess::Private),
        "{}",
        path.display()
    );
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            assert_private(&entry.unwrap().path());
        }
    }
}

#[sqlx::test(migrations = false)]
async fn only_ateneo_can_read_what_it_creates(pool: PgPool) {
    let folder = Folder::new("private");
    let storage = prepare(&pool, &folder).await;
    saved(&pool, &storage, &[1], &[]).await;
    saved(&pool, &storage, &[2], &[]).await;
    assert_private(&folder.data());
}

#[sqlx::test(migrations = false)]
async fn the_permissions_of_an_existing_folder_do_not_change(pool: PgPool) {
    let folder = Folder::new("private-existing");
    fs::create_dir(folder.data()).unwrap();
    let before = file_access(&folder.data()).unwrap();

    prepare(&pool, &folder).await;

    assert_eq!(file_access(&folder.data()).unwrap(), before);
    assert_private(&folder.data().join("objetos"));
    assert_private(&folder.data().join("temporal"));
}

#[sqlx::test(migrations = false)]
async fn versions_and_rows_stay_together(pool: PgPool) {
    let folder = Folder::new("together");
    let storage = prepare(&pool, &folder).await;
    assert_eq!(saved(&pool, &storage, &[1, 2], &[]).await.head, 1);
    assert_same_state(&pool, &folder, &[1, 2]).await;
    assert_eq!(saved(&pool, &storage, &[3], &[1]).await.head, 2);
    assert_same_state(&pool, &folder, &[2, 3]).await;
}

#[sqlx::test(migrations = false)]
async fn a_first_upload_that_was_not_saved_leaves_the_state(pool: PgPool) {
    let folder = Folder::new("first-lost");
    let storage = prepare(&pool, &folder).await;
    lost(&pool, &storage, &[1], &[]).await;
    assert_eq!(head(&pool).await, None);

    assert_eq!(saved(&pool, &storage, &[2], &[]).await.head, 2);

    assert_same_state(&pool, &folder, &[2]).await;
    assert_eq!(folder.inventory().content().count(), 2);
}

#[sqlx::test(migrations = false)]
async fn several_uploads_that_were_not_saved_leave_the_state(pool: PgPool) {
    let folder = Folder::new("several-lost");
    let storage = prepare(&pool, &folder).await;
    saved(&pool, &storage, &[1], &[]).await;
    for number in [2, 3, 4] {
        lost(&pool, &storage, &[number], &[]).await;
    }
    assert_eq!(head(&pool).await, Some(1));

    assert_eq!(saved(&pool, &storage, &[5], &[]).await.head, 5);

    assert_same_state(&pool, &folder, &[1, 5]).await;
    assert_eq!(folder.inventory().content().count(), 5);
}

#[sqlx::test(migrations = false)]
async fn a_removal_that_was_not_saved_can_be_repeated(pool: PgPool) {
    let folder = Folder::new("removal-lost");
    let storage = prepare(&pool, &folder).await;
    saved(&pool, &storage, &[1, 2], &[]).await;
    lost(&pool, &storage, &[], &[1]).await;

    let mut tx = pool.begin().await.unwrap();
    let error = write(&storage, &mut tx, &[3], &[]).await.unwrap_err();
    assert_eq!(error.code(), "removed_file");
    tx.rollback().await.unwrap();

    let placed = saved(&pool, &storage, &[], &[1]).await;
    assert_eq!((placed.head, placed.removed), (2, vec![(name(1), 2)]));
    assert_same_state(&pool, &folder, &[2]).await;
}

#[sqlx::test(migrations = false)]
async fn a_disk_older_than_the_database_is_not_written(pool: PgPool) {
    let folder = Folder::new("older");
    let storage = prepare(&pool, &folder).await;
    saved(&pool, &storage, &[1], &[]).await;
    sqlx::query("UPDATE storage_objects SET head = 2")
        .execute(&pool)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    let error = write(&storage, &mut tx, &[2], &[]).await.unwrap_err();
    assert_eq!(error.code(), "older_object");
    tx.rollback().await.unwrap();

    let id = format!("urn:uuid:{OBJECT}");
    let object = folder.data().join("objetos").join(object_path(&id));
    fs::remove_dir_all(object).unwrap();
    let mut tx = pool.begin().await.unwrap();
    let error = write(&storage, &mut tx, &[2], &[]).await.unwrap_err();
    assert_eq!(error.code(), "missing_object");
}

#[sqlx::test(migrations = false)]
async fn a_failed_write_changes_nothing_even_if_the_caller_commits(pool: PgPool) {
    let folder = Folder::new("failed");
    let storage = prepare(&pool, &folder).await;
    let mut tx = pool.begin().await.unwrap();
    let error = write(&storage, &mut tx, &[], &[]).await.unwrap_err();
    assert_eq!(error.code(), "empty_change");
    tx.commit().await.unwrap();
    assert_eq!(head(&pool).await, None);
}

#[sqlx::test(migrations = false)]
async fn two_writes_of_the_same_new_object_wait_for_each_other(pool: PgPool) {
    let folder = Folder::new("same-object");
    let storage = prepare(&pool, &folder).await;
    let (one, two) = tokio::join!(
        saved(&pool, &storage, &[1], &[]),
        saved(&pool, &storage, &[2], &[])
    );
    assert_eq!(BTreeSet::from([one.head, two.head]), BTreeSet::from([1, 2]));
    assert_same_state(&pool, &folder, &[1, 2]).await;
}

async fn wait_until_locked(pool: &PgPool) {
    for _ in 0..200 {
        let free: Option<i32> = sqlx::query_scalar(
            "SELECT head FROM storage_objects WHERE id = $1 FOR UPDATE SKIP LOCKED",
        )
        .bind(OBJECT)
        .fetch_optional(pool)
        .await
        .unwrap();
        if free.is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the row was never locked");
}

fn hold(folder: &Folder) -> File {
    let lock = File::options()
        .write(true)
        .open(folder.data().join("escritura.lock"))
        .unwrap();
    lock.lock().unwrap();
    lock
}

#[sqlx::test(migrations = false)]
async fn a_cancelled_write_never_writes_later(pool: PgPool) {
    let folder = Folder::new("cancelled");
    let storage = prepare(&pool, &folder).await;
    saved(&pool, &storage, &[1], &[]).await;
    let held = hold(&folder);
    let task = tokio::spawn({
        let (pool, storage) = (pool.clone(), storage.clone());
        async move { saved(&pool, &storage, &[2], &[]).await }
    });
    wait_until_locked(&pool).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    drop(held);

    assert_eq!(saved(&pool, &storage, &[3], &[]).await.head, 2);
    assert_same_state(&pool, &folder, &[1, 3]).await;
}

#[sqlx::test(migrations = false)]
async fn a_write_that_lost_its_connection_while_waiting_writes_nothing(pool: PgPool) {
    let folder = Folder::new("disconnected");
    let storage = prepare(&pool, &folder).await;
    saved(&pool, &storage, &[1], &[]).await;
    let held = hold(&folder);
    let mut tx = pool.begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let task = tokio::spawn({
        let storage = storage.clone();
        async move { write(&storage, &mut tx, &[2], &[]).await }
    });
    wait_until_locked(&pool).await;
    let ended: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1, 5000)")
        .bind(pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(ended);
    drop(held);

    assert_eq!(task.await.unwrap().unwrap_err().code(), "database_failed");
    assert_eq!(folder.inventory().head(), 1);
    assert_eq!(saved(&pool, &storage, &[3], &[]).await.head, 2);
    assert_same_state(&pool, &folder, &[1, 3]).await;
}
