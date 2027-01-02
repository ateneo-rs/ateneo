// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::ocfl::disk::{Disk, WAITS, is_busy};
use crate::ocfl::watch::Step;
use crate::ocfl::{
    Checksum, Inventory, MAX_INVENTORY_BYTES, MAX_SIDECAR_BYTES, OcflError, object_path,
};

const ID: &str = "urn:uuid:00000000-0000-4000-8000-000000000001";
const LAYOUT: &str = "0004-hashed-n-tuple-storage-layout";
const START: i64 = 1_790_000_000;

type Outcome<T> = Result<T, StoreError>;
type Damage = (&'static str, fn(&Path));
#[cfg(windows)]
type Hold = (Step, fn(&Path) -> PathBuf, u32);

struct Folder(PathBuf);

impl Folder {
    fn new(test: &str) -> Self {
        let path = std::env::temp_dir().join(format!("ateneo-store-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("data/staging")).unwrap();
        Self(path)
    }

    fn data(&self) -> PathBuf {
        self.0.join("data")
    }

    fn store(&self) -> Store {
        Store::create(&places(&self.data())).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn places(data: &Path) -> Places {
    Places {
        root: data.join("objects"),
        staging: data.join("staging"),
        lock: data.join("write.lock"),
    }
}

fn object(data: &Path, id: &str) -> PathBuf {
    data.join("objects").join(object_path(id))
}

fn name(number: u32) -> ContentName {
    let mut id = [0xab; 16];
    id[12..].copy_from_slice(&number.to_be_bytes());
    ContentName::new(id, "pdf").unwrap()
}

fn names(numbers: &[u32]) -> Vec<ContentName> {
    numbers.iter().copied().map(name).collect()
}

fn body(number: u32) -> Vec<u8> {
    format!("content {number}").repeat(20_000).into_bytes()
}

#[derive(Clone, Copy)]
struct Write<'a> {
    id: &'a str,
    known_head: u32,
    current: &'a [u32],
    add: &'a [u32],
    remove: &'a [u32],
}

fn on(known_head: u32, current: &'static [u32]) -> Write<'static> {
    Write {
        id: ID,
        known_head,
        current,
        add: &[],
        remove: &[],
    }
}

impl<'a> Write<'a> {
    fn add(self, add: &'a [u32]) -> Self {
        Self { add, ..self }
    }

    fn remove(self, remove: &'a [u32]) -> Self {
        Self { remove, ..self }
    }

    fn run(self, store: &Store) -> Outcome<Placed> {
        self.run_with(store, &mut Live)
    }

    fn run_with<W: Watch>(self, store: &Store, watch: &mut W) -> Outcome<Placed> {
        let mut draft = store.draft_with(watch)?;
        for number in self.add {
            draft.add_with(name(*number), body(*number).as_slice(), watch)?;
        }
        let request = Request {
            id: self.id.to_string(),
            known_head: self.known_head,
            created: Timestamp::from_unix(START).unwrap(),
            current: names(self.current),
            remove: names(self.remove),
        };
        store.write_with(store.lock_with(watch)?, draft, &request, watch)
    }
}

fn walk(path: &Path, found: &mut Vec<PathBuf>) {
    found.push(path.to_path_buf());
    if path.is_dir() {
        let mut inside: Vec<_> = fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        inside.sort();
        for path in inside {
            walk(&path, found);
        }
    }
}

fn everything(path: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(path, &mut found);
    found
}

fn contents(path: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    everything(path)
        .into_iter()
        .filter(|path| path.is_file())
        .map(|path| (path.clone(), fs::read(path).unwrap()))
        .collect()
}

fn entries(path: &Path) -> BTreeSet<String> {
    fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(ToString::to_string).collect()
}

fn read_inventory(folder: &Path, id: &str) -> Inventory {
    let inventory = fs::read(folder.join("inventory.json")).unwrap();
    let sidecar = fs::read(folder.join("inventory.json.sha512")).unwrap();
    Inventory::read(&inventory, &sidecar, id).unwrap()
}

fn assert_valid(data: &Path, id: &str, head: u32, current: &[u32]) {
    let object = object(data, id);
    let root = read_inventory(&object, id);
    assert_eq!(root.head(), head);
    assert_eq!(
        root.current().cloned().collect::<BTreeSet<_>>(),
        names(current).into_iter().collect()
    );

    let mut expected = set(&[
        "0=ocfl_object_1.1",
        "inventory.json",
        "inventory.json.sha512",
    ]);
    let mut files = BTreeSet::new();
    for number in 1..=head {
        let version = object.join(format!("v{number}"));
        assert_eq!(read_inventory(&version, id).head(), number);
        expected.insert(format!("v{number}"));
        if version.join("content").exists() {
            for file in entries(&version.join("content")) {
                files.insert(format!("v{number}/content/{file}"));
            }
        }
    }
    assert_eq!(entries(&object), expected);
    assert_eq!(
        fs::read(object.join("0=ocfl_object_1.1")).unwrap(),
        b"ocfl_object_1.1\n"
    );
    for file in ["inventory.json", "inventory.json.sha512"] {
        assert_eq!(
            fs::read(object.join(file)).unwrap(),
            fs::read(object.join(format!("v{head}")).join(file)).unwrap()
        );
    }
    let mut listed = BTreeSet::new();
    for (path, checksum) in root.content() {
        let bytes = fs::read(object.join(path.to_string())).unwrap();
        assert_eq!(Checksum::of(&bytes), *checksum);
        listed.insert(path.to_string());
    }
    assert_eq!(listed, files);

    for path in everything(&data.join("objects")) {
        assert!(!path.is_dir() || !entries(&path).is_empty(), "{path:?}");
    }
}

fn copy(from: &Path, to: &Path) {
    for path in everything(from) {
        let target = to.join(path.strip_prefix(from).unwrap());
        if path.is_dir() {
            fs::create_dir_all(target).unwrap();
        } else if path.file_name() != Some(OsStr::new("write.lock")) {
            fs::copy(path, target).unwrap();
        }
    }
}

struct Snapshots {
    data: PathBuf,
    taken: Vec<(Step, PathBuf)>,
}

impl Snapshots {
    fn of(folder: &Folder) -> Self {
        Self {
            data: folder.data(),
            taken: Vec::new(),
        }
    }
}

impl Watch for Snapshots {
    fn reached(&mut self, step: Step) {
        if self.taken.iter().any(|(taken, _)| *taken == step) {
            return;
        }
        let target = self.data.with_file_name(format!("cut-{step:?}"));
        copy(&self.data, &target);
        self.taken.push((step, target));
    }
}

fn cut_first_version(step: Step, left: u32) {
    let folder = Folder::new(&format!("first-{step:?}"));
    let store = folder.store();
    let mut snapshots = Snapshots::of(&folder);
    on(0, &[])
        .add(&[1])
        .run_with(&store, &mut snapshots)
        .unwrap();
    let (_, data) = snapshots
        .taken
        .iter()
        .find(|(taken, _)| *taken == step)
        .expect("the step was never reached");

    let store = Store::open(&places(data)).unwrap();
    let placed = on(0, &[]).add(&[2]).run(&store).unwrap();

    assert_eq!(placed.head, left + 1);
    assert_valid(data, ID, left + 1, &[2]);
}

fn cut_next_version(step: Step, left: u32) {
    let folder = Folder::new(&format!("next-{step:?}"));
    let store = folder.store();
    on(0, &[]).add(&[1, 2]).run(&store).unwrap();
    let mut snapshots = Snapshots::of(&folder);
    on(1, &[1, 2])
        .add(&[3])
        .run_with(&store, &mut snapshots)
        .unwrap();
    let (_, data) = snapshots
        .taken
        .iter()
        .find(|(taken, _)| *taken == step)
        .expect("the step was never reached");

    let store = Store::open(&places(data)).unwrap();
    let placed = on(1, &[1, 2]).add(&[4]).run(&store).unwrap();

    assert_eq!(placed.head, left + 1);
    assert_valid(data, ID, left + 1, &[1, 2, 4]);
}

#[test]
fn cut_after_creating_the_draft() {
    cut_first_version(Step::DraftCreated, 0);
    cut_next_version(Step::DraftCreated, 1);
}

#[test]
fn cut_with_half_of_the_content() {
    cut_first_version(Step::ContentPartial, 0);
    cut_next_version(Step::ContentPartial, 1);
}

#[test]
fn cut_after_flushing_the_content() {
    cut_first_version(Step::ContentFlushed, 0);
    cut_next_version(Step::ContentFlushed, 1);
}

#[test]
fn cut_after_building_the_version() {
    cut_first_version(Step::VersionBuilt, 0);
    cut_next_version(Step::VersionBuilt, 1);
}

#[test]
fn cut_after_flushing_the_version() {
    cut_first_version(Step::VersionFlushed, 0);
    cut_next_version(Step::VersionFlushed, 1);
}

#[test]
fn cut_after_moving_the_first_version() {
    cut_first_version(Step::VersionMoved, 1);
}

#[test]
fn cut_after_moving_the_next_version() {
    cut_next_version(Step::VersionMoved, 2);
}

#[test]
fn cut_between_the_inventory_and_its_sidecar() {
    cut_next_version(Step::InventoryReplaced, 2);
}

#[test]
fn cut_after_replacing_the_sidecar() {
    cut_next_version(Step::SidecarReplaced, 2);
}

#[test]
fn cut_after_verifying() {
    cut_first_version(Step::Verified, 1);
    cut_next_version(Step::Verified, 2);
}

#[test]
fn the_partial_content_cut_really_has_half_of_the_content() {
    let folder = Folder::new("partial");
    let store = folder.store();
    let mut snapshots = Snapshots::of(&folder);
    on(0, &[])
        .add(&[1])
        .run_with(&store, &mut snapshots)
        .unwrap();
    let (_, data) = snapshots
        .taken
        .iter()
        .find(|(step, _)| *step == Step::ContentPartial)
        .unwrap();
    let sizes: Vec<_> = contents(&data.join("staging"))
        .into_values()
        .map(|bytes| bytes.len())
        .collect();
    assert_eq!(sizes.len(), 1);
    assert!(sizes[0] > 0 && sizes[0] < body(1).len(), "{sizes:?}");
}

#[test]
fn files_left_by_several_cuts_are_dropped_from_the_state() {
    let folder = Folder::new("several");
    let store = folder.store();
    on(0, &[]).add(&[1]).run(&store).unwrap();
    for (number, head) in [(2, 2), (3, 3), (4, 4)] {
        let placed = on(1, &[1]).add(&[number]).run(&store).unwrap();
        assert_eq!(placed.head, head);
    }

    let placed = on(1, &[1]).add(&[5]).run(&store).unwrap();

    assert_eq!(placed.head, 5);
    assert_eq!(placed.added.len(), 1);
    assert!(placed.removed.is_empty());
    assert_valid(&folder.data(), ID, 5, &[1, 5]);
    for number in 2..=4 {
        let left = ContentPath {
            version: number,
            name: name(number),
        };
        let path = object(&folder.data(), ID).join(left.to_string());
        assert_eq!(fs::read(path).unwrap(), body(number));
    }
}

#[test]
fn a_first_version_left_several_times_is_dropped_from_the_state() {
    let folder = Folder::new("first-several");
    let store = folder.store();
    on(0, &[]).add(&[1]).run(&store).unwrap();
    on(0, &[]).add(&[2]).run(&store).unwrap();

    on(0, &[]).add(&[3]).run(&store).unwrap();

    assert_valid(&folder.data(), ID, 3, &[3]);
}

#[test]
fn a_root_several_versions_behind_is_finished() {
    let folder = Folder::new("far-behind");
    let store = folder.store();
    on(0, &[]).add(&[1]).run(&store).unwrap();
    on(1, &[1]).add(&[2]).run(&store).unwrap();
    on(2, &[1, 2]).add(&[3]).run(&store).unwrap();
    let object = object(&folder.data(), ID);
    for file in ["inventory.json", "inventory.json.sha512"] {
        fs::copy(object.join("v1").join(file), object.join(file)).unwrap();
    }

    on(1, &[1]).add(&[4]).run(&store).unwrap();

    assert_valid(&folder.data(), ID, 4, &[1, 4]);
}

#[test]
fn a_new_sidecar_with_an_old_inventory_is_finished() {
    let folder = Folder::new("sidecar-first");
    let store = folder.store();
    on(0, &[]).add(&[1]).run(&store).unwrap();
    on(1, &[1]).add(&[2]).run(&store).unwrap();
    let object = object(&folder.data(), ID);
    fs::copy(
        object.join("v1/inventory.json"),
        object.join("inventory.json"),
    )
    .unwrap();

    on(2, &[1, 2]).add(&[3]).run(&store).unwrap();

    assert_valid(&folder.data(), ID, 3, &[1, 2, 3]);
}

#[test]
fn a_damaged_object_is_never_repaired_or_overwritten() {
    let damages: [Damage; 10] = [
        ("other history", |object| {
            let change = Change {
                created: Timestamp::from_unix(START).unwrap(),
                add: vec![NewFile {
                    name: name(7),
                    checksum: Checksum::of(b"other"),
                }],
                remove: Vec::new(),
            };
            let other = Inventory::first(ID, change).unwrap().write().unwrap();
            for folder in [object.join("v1"), object.to_path_buf()] {
                fs::write(folder.join("inventory.json"), &other.inventory).unwrap();
                fs::write(folder.join("inventory.json.sha512"), &other.sidecar).unwrap();
            }
        }),
        ("root cut", |object| {
            cut_in_half(&object.join("inventory.json"));
        }),
        ("root zeros", |object| zeros(&object.join("inventory.json"))),
        ("root missing", |object| {
            fs::remove_file(object.join("inventory.json")).unwrap();
        }),
        ("sidecar cut", |object| {
            cut_in_half(&object.join("inventory.json.sha512"));
        }),
        ("version cut", |object| {
            cut_in_half(&object.join("v2/inventory.json"));
        }),
        ("version zeros", |object| {
            zeros(&object.join("v2/inventory.json"));
        }),
        ("version gap", |object| {
            fs::rename(object.join("v1"), object.join("v3")).unwrap();
        }),
        ("declaration", |object| {
            fs::write(object.join("0=ocfl_object_1.1"), "ocfl_object_1.0\n").unwrap();
        }),
        ("unfinished content", |object| {
            for file in ["inventory.json", "inventory.json.sha512"] {
                fs::copy(object.join("v1").join(file), object.join(file)).unwrap();
            }
            zeros(&object.join(format!("v2/content/{}", name(2))));
        }),
    ];
    for (damage, apply) in damages {
        let folder = Folder::new(&format!("damaged-{}", damage.replace(' ', "-")));
        let store = folder.store();
        on(0, &[]).add(&[1]).run(&store).unwrap();
        on(1, &[1]).add(&[2]).run(&store).unwrap();
        apply(&object(&folder.data(), ID));
        let before = contents(&folder.data().join("objects"));

        let result = on(2, &[1, 2]).add(&[3]).run(&store);

        assert_eq!(result, Err(StoreError::DamagedObject), "{damage}");
        assert_eq!(contents(&folder.data().join("objects")), before, "{damage}");
    }
}

fn cut_in_half(path: &Path) {
    let bytes = fs::read(path).unwrap();
    fs::write(path, &bytes[..bytes.len() / 2]).unwrap();
}

fn zeros(path: &Path) {
    let bytes = fs::read(path).unwrap();
    fs::write(path, vec![0; bytes.len()]).unwrap();
}

#[test]
fn oversized_inventories_are_never_loaded() {
    for (file, limit) in [
        ("inventory.json", MAX_INVENTORY_BYTES),
        ("inventory.json.sha512", MAX_SIDECAR_BYTES),
    ] {
        let folder = Folder::new(&format!("oversized-{limit}"));
        let store = folder.store();
        on(0, &[]).add(&[1]).run(&store).unwrap();
        let path = object(&folder.data(), ID).join(file);
        fs::write(&path, vec![b' '; limit + 1]).unwrap();
        let data = places(&folder.data());
        let mut live = Live;
        let mut disk = Disk::new(&data, &mut live);

        let result = disk.read(&path, limit);
        assert_eq!(result, Err(StoreError::Inventory(OcflError::TooLarge)));
        fs::write(&path, vec![b' '; limit]).unwrap();
        assert_eq!(disk.read(&path, limit).unwrap().unwrap().len(), limit);

        let result = on(1, &[1]).add(&[2]).run(&store);
        assert_eq!(result, Err(StoreError::DamagedObject), "{file}");
    }
}

#[test]
fn the_root_has_its_three_files() {
    let folder = Folder::new("root");
    folder.store();
    let root = folder.data().join("objects");
    let config = root.join("extensions").join(LAYOUT).join("config.json");

    assert_eq!(
        contents(&root).into_keys().collect::<BTreeSet<_>>(),
        [
            root.join("0=ocfl_1.1"),
            root.join("ocfl_layout.json"),
            config.clone()
        ]
        .into()
    );
    assert_eq!(fs::read(root.join("0=ocfl_1.1")).unwrap(), b"ocfl_1.1\n");
    let layout: Value =
        serde_json::from_slice(&fs::read(root.join("ocfl_layout.json")).unwrap()).unwrap();
    assert_eq!(layout["extension"], LAYOUT);
    assert!(layout["description"].is_string());
    let config: Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
    assert_eq!(
        config,
        json!({
            "extensionName": LAYOUT,
            "digestAlgorithm": "sha256",
            "tupleSize": 3,
            "numberOfTuples": 3,
            "shortObjectRoot": false
        })
    );
    assert!(entries(&folder.data().join("staging")).is_empty());
}

#[test]
fn a_different_root_is_not_opened() {
    let config = format!("extensions/{LAYOUT}/config.json");
    let changes = [
        ("0=ocfl_1.1", "ocfl_1.0\n"),
        ("0=ocfl_1.0", "ocfl_1.0\n"),
        (
            "ocfl_layout.json",
            r#"{"extension":"0002-flat-direct-storage-layout","description":"x"}"#,
        ),
        ("ocfl_layout.json", "{"),
        (
            config.as_str(),
            r#"{"extensionName":"0004-hashed-n-tuple-storage-layout","tupleSize":2}"#,
        ),
    ];
    for (position, (file, text)) in changes.into_iter().enumerate() {
        let folder = Folder::new(&format!("other-root-{position}"));
        folder.store();
        fs::write(folder.data().join("objects").join(file), text).unwrap();
        let result = Store::open(&places(&folder.data()));
        assert_eq!(
            result.err(),
            Some(StoreError::UnsupportedStore),
            "{file} {text}"
        );
    }
}

#[test]
fn a_root_is_never_replaced_or_invented() {
    let folder = Folder::new("existing");
    let missing = Store::open(&places(&folder.data()));
    assert_eq!(missing.err(), Some(StoreError::StoreNotFound));

    let store = folder.store();
    on(0, &[]).add(&[1]).run(&store).unwrap();
    let again = Store::create(&places(&folder.data()));

    assert_eq!(again.err(), Some(StoreError::StoreExists));
    assert_valid(&folder.data(), ID, 1, &[1]);
}

#[test]
fn the_first_version_is_complete() {
    let folder = Folder::new("first");
    let store = folder.store();

    let placed = on(0, &[]).add(&[1, 2]).run(&store).unwrap();

    assert_eq!(placed.head, 1);
    let added: Vec<_> = placed.added.iter().map(ToString::to_string).collect();
    assert_eq!(
        added,
        [
            format!("v1/content/{}", name(1)),
            format!("v1/content/{}", name(2))
        ]
    );
    assert_valid(&folder.data(), ID, 1, &[1, 2]);
    assert!(entries(&folder.data().join("staging")).is_empty());
}

#[test]
fn a_new_version_does_not_change_the_previous_ones() {
    let folder = Folder::new("immutable");
    let store = folder.store();
    on(0, &[]).add(&[1]).run(&store).unwrap();
    let first = object(&folder.data(), ID).join("v1");
    let before = contents(&first);

    on(1, &[1]).add(&[2]).run(&store).unwrap();

    assert_eq!(contents(&first), before);
    assert_valid(&folder.data(), ID, 2, &[1, 2]);
}

#[test]
fn removing_does_not_create_a_content_folder() {
    let folder = Folder::new("remove");
    let store = folder.store();
    on(0, &[]).add(&[1, 2]).run(&store).unwrap();

    let placed = on(1, &[1, 2]).remove(&[1]).run(&store).unwrap();

    assert_eq!(placed.head, 2);
    assert_eq!(placed.removed, [(name(1), 2)]);
    assert!(!object(&folder.data(), ID).join("v2/content").exists());
    assert_valid(&folder.data(), ID, 2, &[2]);
}

#[test]
fn repeating_a_removal_returns_the_version_that_did_it() {
    let folder = Folder::new("repeat");
    let store = folder.store();
    on(0, &[]).add(&[1, 2]).run(&store).unwrap();
    on(1, &[1, 2]).remove(&[1]).run(&store).unwrap();
    let before = contents(&folder.data().join("objects"));

    let placed = on(1, &[1, 2]).remove(&[1]).run(&store).unwrap();

    assert_eq!(placed.head, 2);
    assert_eq!(placed.removed, [(name(1), 2)]);
    assert!(placed.added.is_empty());
    assert_eq!(contents(&folder.data().join("objects")), before);
}

#[test]
fn a_file_removed_only_on_disk_stops_the_write_until_it_is_removed_again() {
    let folder = Folder::new("removed-on-disk");
    let store = folder.store();
    on(0, &[]).add(&[1, 2]).run(&store).unwrap();
    on(1, &[1, 2]).remove(&[1]).run(&store).unwrap();

    let result = on(1, &[1, 2]).add(&[3]).run(&store);
    assert_eq!(result, Err(StoreError::RemovedFile));

    let placed = on(1, &[1, 2]).add(&[3]).remove(&[1]).run(&store).unwrap();
    assert_eq!(placed.removed, [(name(1), 2)]);
    assert_valid(&folder.data(), ID, 3, &[2, 3]);
}

#[test]
fn a_disk_behind_the_database_is_not_written() {
    let folder = Folder::new("behind");
    let store = folder.store();
    let result = on(1, &[1]).add(&[2]).run(&store);
    assert_eq!(result, Err(StoreError::MissingObject));
    let root = entries(&folder.data().join("objects"));
    assert_eq!(root, set(&["0=ocfl_1.1", "extensions", "ocfl_layout.json"]));

    on(0, &[]).add(&[1]).run(&store).unwrap();
    let result = on(2, &[1, 2]).add(&[3]).run(&store);
    assert_eq!(result, Err(StoreError::OlderObject));
    let result = on(1, &[1, 2]).add(&[3]).run(&store);
    assert_eq!(result, Err(StoreError::MissingFile));
    assert_valid(&folder.data(), ID, 1, &[1]);
}

#[test]
fn changes_that_make_no_sense_are_rejected() {
    let folder = Folder::new("nonsense");
    let store = folder.store();
    let empty = on(0, &[]).run(&store);
    assert_eq!(empty, Err(StoreError::Inventory(OcflError::EmptyChange)));
    on(0, &[]).add(&[1]).run(&store).unwrap();
    let empty = on(1, &[1]).run(&store);
    assert_eq!(empty, Err(StoreError::Inventory(OcflError::EmptyChange)));
    let unknown = on(1, &[1]).remove(&[9]).run(&store);
    assert_eq!(unknown, Err(StoreError::Inventory(OcflError::UnknownFile)));

    let mut draft = store.draft().unwrap();
    draft.add(name(5), b"one".as_slice()).unwrap();
    let repeated = draft.add(name(5), b"two".as_slice());
    assert_eq!(
        repeated,
        Err(StoreError::Inventory(OcflError::DuplicatePath))
    );
    assert_valid(&folder.data(), ID, 1, &[1]);
}

struct Failing;

impl Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::ConnectionReset.into())
    }
}

#[test]
fn a_draft_that_failed_is_never_written() {
    let folder = Folder::new("broken");
    let store = folder.store();
    let mut draft = store.draft().unwrap();
    draft.add(name(1), b"one".as_slice()).unwrap();
    assert_eq!(draft.add(name(2), Failing), Err(StoreError::Disk(None)));

    let request = Request {
        id: ID.to_string(),
        known_head: 0,
        created: Timestamp::from_unix(START).unwrap(),
        current: Vec::new(),
        remove: Vec::new(),
    };
    let result = store.write(store.lock().unwrap(), draft, &request);

    assert_eq!(result, Err(StoreError::BrokenDraft));
    assert!(!object(&folder.data(), ID).exists());
    assert!(entries(&folder.data().join("staging")).is_empty());
}

#[test]
fn two_objects_share_the_first_folder() {
    let mut seen = BTreeMap::new();
    let (one, two) = (0..)
        .find_map(|number: u32| {
            let id = format!("urn:uuid:{number}");
            let prefix = object_path(&id)[..3].to_string();
            seen.insert(prefix, id.clone()).map(|other| (other, id))
        })
        .unwrap();
    let folder = Folder::new("shared");
    let store = folder.store();
    for id in [&one, &two] {
        let write = Write { id, ..on(0, &[]) };
        write.add(&[1]).run(&store).unwrap();
    }
    for id in [&one, &two] {
        assert_valid(&folder.data(), id, 1, &[1]);
    }
}

#[test]
fn two_writers_never_lose_a_version() {
    let folder = Folder::new("writers");
    let store = folder.store();
    thread::scope(|scope| {
        for writer in 0..2 {
            let store = &store;
            scope.spawn(move || {
                for number in 0..8 {
                    let add = [100 * writer + number];
                    on(0, &[]).add(&add).run(store).unwrap();
                }
            });
        }
    });
    let root = read_inventory(&object(&folder.data(), ID), ID);
    assert_eq!(root.head(), 16);
    assert_eq!(root.content().count(), 16);
    let last: Vec<u32> = (0..200)
        .filter(|number| root.current().any(|current| *current == name(*number)))
        .collect();
    assert_valid(&folder.data(), ID, 16, &last);
}

struct Corrupting(PathBuf);

impl Watch for Corrupting {
    fn reached(&mut self, step: Step) {
        if step == Step::VersionMoved {
            zeros(&self.0);
        }
    }
}

#[test]
fn content_changed_before_reading_it_back_is_an_error() {
    let folder = Folder::new("changed");
    let store = folder.store();
    let path = object(&folder.data(), ID).join(format!("v1/content/{}", name(1)));
    let result = on(0, &[]).add(&[1]).run_with(&store, &mut Corrupting(path));
    assert_eq!(result, Err(StoreError::ChangedContent));
}

#[derive(Default)]
struct Order {
    root: PathBuf,
    flushed: HashSet<PathBuf>,
    moves: usize,
}

impl Watch for Order {
    fn flushed(&mut self, path: &Path) {
        self.flushed.insert(path.to_path_buf());
    }

    fn moving(&mut self, from: &Path, to: &Path) {
        if to.starts_with(&self.root) {
            self.moves += 1;
            for path in everything(from) {
                assert!(self.flushed.contains(&path), "{path:?}");
            }
        }
    }

    fn reached(&mut self, step: Step) {
        if step == Step::Verified {
            let moved: Vec<_> = self
                .flushed
                .iter()
                .filter(|path| path.starts_with(&self.root))
                .collect();
            assert!(!moved.is_empty());
        }
    }
}

#[test]
fn everything_is_flushed_before_moving_it() {
    let folder = Folder::new("order");
    let store = folder.store();
    let mut order = Order {
        root: fs::canonicalize(folder.data().join("objects")).unwrap(),
        ..Order::default()
    };
    on(0, &[]).add(&[1]).run_with(&store, &mut order).unwrap();
    assert_eq!(order.moves, 1);
    order.flushed.clear();
    on(1, &[1]).add(&[2]).run_with(&store, &mut order).unwrap();
    assert_eq!(order.moves, 4);
}

#[derive(Default)]
struct Clock(Vec<Duration>);

impl Watch for Clock {
    fn wait(&mut self, time: Duration) {
        self.0.push(time);
    }
}

#[test]
fn waits_grow_up_to_ten_seconds() {
    assert_eq!(WAITS.iter().sum::<Duration>(), Duration::from_secs(10));
    assert_eq!(WAITS.first(), Some(&Duration::from_millis(50)));
    assert!(WAITS.iter().all(|wait| *wait <= Duration::from_secs(2)));
}

#[cfg(windows)]
#[test]
fn only_busy_files_are_retried() {
    for code in [5, 32, 33] {
        assert!(is_busy(Some(code)), "{code}");
    }
    for code in [2, 3, 17, 80, 112, 145, 183, 1314] {
        assert!(!is_busy(Some(code)), "{code}");
    }
    assert!(!is_busy(None));
}

#[cfg(unix)]
#[test]
fn nothing_is_retried() {
    for code in 1..200 {
        assert!(!is_busy(Some(code)), "{code}");
    }
    assert!(!is_busy(None));
}

#[cfg(windows)]
#[test]
fn the_waits_are_shared_by_the_whole_write() {
    let busy = || io::Error::from_raw_os_error(32);
    let folder = Folder::new("waits");
    let data = places(&folder.data());
    let mut clock = Clock::default();
    let mut disk = Disk::new(&data, &mut clock);

    let mut failures = 3;
    let first = disk.attempt(|| {
        if failures == 0 {
            return Ok(7);
        }
        failures -= 1;
        Err(busy())
    });
    assert_eq!(first, Ok(7));
    let second: Outcome<()> = disk.attempt(|| Err(busy()));
    assert_eq!(second, Err(StoreError::Busy(Some(32))));
    assert_eq!(clock.0, WAITS);

    let mut clock = Clock::default();
    let mut disk = Disk::new(&data, &mut clock);
    let other: Outcome<()> = disk.attempt(|| Err(io::Error::from_raw_os_error(112)));
    assert_eq!(other, Err(StoreError::NoSpace(Some(112))));
    assert!(clock.0.is_empty());
}

#[cfg(windows)]
struct Antivirus {
    at: Step,
    path: fn(&Path) -> PathBuf,
    data: PathBuf,
    release: bool,
    held: Option<fs::File>,
    waited: Vec<Duration>,
}

#[cfg(windows)]
impl Watch for Antivirus {
    fn reached(&mut self, step: Step) {
        use std::os::windows::fs::OpenOptionsExt;

        if step == self.at {
            let file = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open((self.path)(&self.data));
            self.held = Some(file.unwrap());
        }
    }

    fn wait(&mut self, time: Duration) {
        self.waited.push(time);
        if self.release {
            self.held = None;
        }
    }
}

#[cfg(windows)]
fn staged_content(data: &Path) -> PathBuf {
    everything(&data.join("staging"))
        .into_iter()
        .find(|path| path.extension() == Some(OsStr::new("pdf")))
        .unwrap()
}

#[cfg(windows)]
fn root_inventory(data: &Path) -> PathBuf {
    object(data, ID).join("inventory.json")
}

#[cfg(windows)]
#[test]
fn a_file_held_by_an_antivirus_is_retried() {
    let holds: [Hold; 2] = [
        (Step::VersionFlushed, staged_content, 1),
        (Step::VersionMoved, root_inventory, 2),
    ];
    for (at, path, left) in holds {
        for release in [true, false] {
            let folder = Folder::new(&format!("antivirus-{at:?}-{release}"));
            let store = folder.store();
            on(0, &[]).add(&[1]).run(&store).unwrap();
            let mut antivirus = Antivirus {
                at,
                path,
                data: folder.data(),
                release,
                held: None,
                waited: Vec::new(),
            };

            let result = on(1, &[1]).add(&[2]).run_with(&store, &mut antivirus);

            if release {
                assert_eq!(result.unwrap().head, 2);
                assert_eq!(antivirus.waited, WAITS[..1]);
                assert_valid(&folder.data(), ID, 2, &[1, 2]);
            } else {
                assert_eq!(result, Err(StoreError::Busy(Some(5))));
                assert_eq!(antivirus.waited, WAITS);
                antivirus.held = None;
                let placed = on(1, &[1]).add(&[3]).run(&store).unwrap();
                assert_eq!(placed.head, left + 1);
                assert_valid(&folder.data(), ID, left + 1, &[1, 3]);
            }
        }
    }
}

#[test]
fn a_busy_store_is_reported() {
    let folder = Folder::new("locked");
    let store = folder.store();
    let held = store.lock().unwrap();
    let mut clock = Clock::default();

    let result = store.lock_with(&mut clock);

    assert_eq!(result.err(), Some(StoreError::Locked));
    assert_eq!(clock.0.iter().sum::<Duration>(), Duration::from_secs(30));
    drop(held);
    assert!(store.lock_with(&mut clock).is_ok());
}

#[cfg(windows)]
fn link(target: &Path, link: &Path) {
    let output = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link.components().collect::<PathBuf>())
        .arg(target)
        .output()
        .unwrap();
    assert!(output.status.success());
}

#[cfg(unix)]
fn link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn links_are_never_followed_to_a_new_object() {
    for level in 1..=4 {
        let folder = Folder::new(&format!("link-{level}"));
        let store = folder.store();
        let outside = folder.0.join("outside");
        fs::create_dir(&outside).unwrap();
        let mut path = folder.data().join("objects");
        for part in object_path(ID).split('/').take(level) {
            path.push(part);
        }
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        link(&outside, &path);

        let result = on(0, &[]).add(&[1]).run(&store);

        assert_eq!(result, Err(StoreError::LinkInPath), "{level}");
        assert!(entries(&outside).is_empty(), "{level}");
    }
}

#[test]
fn links_are_never_followed_inside_an_object() {
    for part in ["v1", "v2", "v2/content"] {
        let folder = Folder::new(&format!("link-in-{}", part.replace('/', "-")));
        let store = folder.store();
        on(0, &[]).add(&[1]).run(&store).unwrap();
        on(1, &[1]).add(&[2]).run(&store).unwrap();
        let object = object(&folder.data(), ID);
        for file in ["inventory.json", "inventory.json.sha512"] {
            fs::copy(object.join("v1").join(file), object.join(file)).unwrap();
        }
        let outside = folder.0.join("outside");
        fs::rename(object.join(part), &outside).unwrap();
        link(&outside, &object.join(part));
        let before = contents(&outside);

        let result = on(2, &[1, 2]).add(&[3]).run(&store);

        assert_eq!(result, Err(StoreError::LinkInPath), "{part}");
        assert_eq!(contents(&outside), before, "{part}");
    }
}

#[test]
fn a_linked_root_or_staging_folder_is_not_used() {
    for part in ["objects", "staging"] {
        let folder = Folder::new(&format!("linked-{part}"));
        let store = folder.store();
        let outside = folder.0.join("outside");
        fs::rename(folder.data().join(part), &outside).unwrap();
        link(&outside, &folder.data().join(part));
        let before = entries(&outside);

        let opened = Store::open(&places(&folder.data()));
        assert_eq!(opened.err(), Some(StoreError::LinkInPath), "{part}");
        let result = on(0, &[]).add(&[1]).run(&store);
        assert_eq!(result, Err(StoreError::LinkInPath), "{part}");
        assert_eq!(entries(&outside), before, "{part}");
    }
}

#[test]
fn the_data_folder_itself_can_be_a_link() {
    let folder = Folder::new("linked-data");
    let linked = folder.0.join("linked");
    link(&folder.data(), &linked);

    let store = Store::create(&places(&linked)).unwrap();
    on(0, &[]).add(&[1]).run(&store).unwrap();

    assert_valid(&folder.data(), ID, 1, &[1]);
}

#[test]
fn errors_are_codes_without_paths() {
    let folder = Folder::new("codes");
    let errors = [
        Store::open(&places(&folder.data())).err().unwrap(),
        Store::create(&places(&folder.data().join("missing")))
            .err()
            .unwrap(),
        StoreError::Busy(Some(5)),
        StoreError::Inventory(OcflError::EmptyChange),
    ];
    for error in errors {
        let text = error.to_string();
        assert!(
            text.bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
            "{text}"
        );
        assert!(!format!("{error:?}").contains("ateneo-store"), "{error:?}");
    }
    assert_eq!(StoreError::Busy(Some(5)).os_code(), Some(5));
}
