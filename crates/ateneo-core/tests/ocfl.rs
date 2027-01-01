// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::BTreeSet;

use ateneo_core::ocfl::{
    Change, Checksum, ContentName, Inventory, MAX_FILES, MAX_INVENTORY_BYTES, MAX_SIDECAR_BYTES,
    MAX_VERSIONS, NewFile, OcflError, Timestamp, object_path,
};
use serde_json::{Value, json};

const ID: &str = "urn:uuid:00000000-0000-4000-8000-000000000001";
const START: i64 = 1_790_000_000;
const ADDRESSES: [&str; 1] = ["https://github.com/ateneo-rs/ateneo"];
const EMPTY_SHA512: &str = "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
                            47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e";

type Outcome<T> = Result<T, OcflError>;

fn name(number: u32) -> ContentName {
    let mut id = [0xab; 16];
    id[12..].copy_from_slice(&number.to_be_bytes());
    ContentName::new(id, "pdf").unwrap()
}

fn sum(number: u32) -> Checksum {
    Checksum::of(&number.to_be_bytes())
}

fn file(number: u32) -> NewFile {
    NewFile {
        name: name(number),
        checksum: sum(number),
    }
}

fn change(add: &[u32], remove: &[u32]) -> Change {
    Change {
        created: Timestamp::from_unix(START).unwrap(),
        add: add.iter().copied().map(file).collect(),
        remove: remove.iter().copied().map(name).collect(),
    }
}

fn sample() -> Inventory {
    Inventory::first(ID, change(&[1, 2], &[]))
        .unwrap()
        .next(change(&[3], &[2]))
        .unwrap()
}

fn text(inventory: &Inventory) -> String {
    String::from_utf8(inventory.write().unwrap().inventory).unwrap()
}

fn read(text: &str) -> Outcome<Inventory> {
    read_bytes(text.as_bytes())
}

fn read_bytes(bytes: &[u8]) -> Outcome<Inventory> {
    let sidecar = format!("{} inventory.json\n", Checksum::of(bytes));
    Inventory::read(bytes, sidecar.as_bytes(), ID)
}

fn code<T>(result: Outcome<T>) -> &'static str {
    result.err().map_or("accepted", |error| error.code())
}

fn replaced(from: &str, to: &str) -> String {
    let good = text(&sample());
    assert!(read(&good).is_ok());
    assert!(good.contains(from), "{from:?} is not in the inventory");
    good.replacen(from, to, 1)
}

fn edited(edit: impl FnOnce(&mut Value)) -> String {
    let good = text(&sample());
    assert!(read(&good).is_ok());
    let mut value: Value = serde_json::from_str(&good).unwrap();
    edit(&mut value);
    value.to_string()
}

fn state(value: &mut Value, version: &str) -> Value {
    value["versions"][version]["state"].clone()
}

#[test]
fn object_paths_match_the_examples_of_the_extension() {
    for (id, path) in [
        (
            "object-01",
            "3c0/ff4/240/3c0ff4240c1e116dba14c7627f2319b58aa3d77606d0d90dfc6161608ac987d4",
        ),
        (
            "..hor/rib:le-$id",
            "487/326/d8c/487326d8c2a3c0b885e23da1469b4d6671fd4e76978924b4443e9e3c316cda6d",
        ),
    ] {
        assert_eq!(object_path(id), path);
    }
}

#[test]
fn object_paths_have_a_fixed_length() {
    let path = object_path(ID);

    assert_eq!(path.len(), 76);
    assert_eq!(object_path(ID), path);
    assert_ne!(object_path(&ID.replace('1', "2")), path);
}

#[test]
fn checksums_are_sha512_in_lowercase() {
    assert_eq!(Checksum::of(b"").to_string(), EMPTY_SHA512);
    assert_eq!(Checksum::parse(EMPTY_SHA512).unwrap(), Checksum::of(b""));

    for bad in [
        String::new(),
        EMPTY_SHA512[1..].to_string(),
        format!("{EMPTY_SHA512}0"),
        EMPTY_SHA512.to_uppercase(),
        EMPTY_SHA512.replacen('c', "g", 1),
        EMPTY_SHA512.replacen('c', " ", 1),
        EMPTY_SHA512.replacen("cf", "ñ", 1),
    ] {
        assert_eq!(code(Checksum::parse(&bad)), "invalid_checksum", "{bad:?}");
    }
}

#[test]
fn names_end_in_a_short_lowercase_extension() {
    let id = [0xab; 16];
    for (extension, expected) in [
        ("pdf", "abababababababababababababababab.pdf"),
        ("7z", "abababababababababababababababab.7z"),
        ("a123456789", "abababababababababababababababab.a123456789"),
    ] {
        let name = ContentName::new(id, extension).unwrap();
        assert_eq!(name.to_string(), expected);
    }

    for bad in [
        "",
        "PDF",
        "Pdf",
        "a1234567890",
        ".pdf",
        "tar.gz",
        "p df",
        "pdf\n",
        "a-b",
        "a_b",
        "a/b",
        "a\\b",
        "pdf:x",
        "ñ",
        "٣",
    ] {
        assert_eq!(
            code(ContentName::new(id, bad)),
            "invalid_extension",
            "{bad:?}"
        );
    }
}

#[test]
fn the_first_version_has_the_expected_json() {
    let new = NewFile {
        name: ContentName::new([0xab; 16], "pdf").unwrap(),
        checksum: Checksum::of(b""),
    };
    let first = Change {
        created: Timestamp::from_unix(START).unwrap(),
        add: vec![new],
        remove: Vec::new(),
    };
    let written = Inventory::first(ID, first).unwrap().write().unwrap();

    let expected = format!(
        r#"{{
  "id": "{ID}",
  "type": "https://ocfl.io/1.1/spec/#inventory",
  "digestAlgorithm": "sha512",
  "head": "v1",
  "manifest": {{
    "{EMPTY_SHA512}": [
      "v1/content/abababababababababababababababab.pdf"
    ]
  }},
  "versions": {{
    "v1": {{
      "created": "2026-09-21T14:13:20Z",
      "message": "Create the object",
      "user": {{
        "name": "Ateneo",
        "address": "https://github.com/ateneo-rs/ateneo"
      }},
      "state": {{
        "{EMPTY_SHA512}": [
          "abababababababababababababababab.pdf"
        ]
      }}
    }}
  }}
}}
"#
    );
    assert_eq!(String::from_utf8(written.inventory).unwrap(), expected);
    assert_eq!(
        written.sidecar,
        format!("{} inventory.json\n", Checksum::of(expected.as_bytes()))
    );
}

#[test]
fn changes_add_versions_and_keep_the_history() {
    let first = Inventory::first(ID, change(&[1, 2], &[])).unwrap();
    let second = first.next(change(&[3], &[2])).unwrap();
    assert_eq!((first.head(), second.head()), (1, 2));

    let before: Value = serde_json::from_str(&text(&first)).unwrap();
    let mut after: Value = serde_json::from_str(&text(&second)).unwrap();
    assert_eq!(after["versions"]["v1"], before["versions"]["v1"]);
    assert_eq!(
        state(&mut after, "v2"),
        json!({
            sum(1).to_string(): [name(1).to_string()],
            sum(3).to_string(): [name(3).to_string()],
        })
    );
    assert_eq!(
        after["manifest"],
        json!({
            sum(1).to_string(): [format!("v1/content/{}", name(1))],
            sum(2).to_string(): [format!("v1/content/{}", name(2))],
            sum(3).to_string(): [format!("v2/content/{}", name(3))],
        })
    );
    let content: Vec<_> = second
        .content()
        .map(|(path, checksum)| (path.to_string(), *checksum))
        .collect();
    assert_eq!(
        content,
        [
            (format!("v1/content/{}", name(1)), sum(1)),
            (format!("v1/content/{}", name(2)), sum(2)),
            (format!("v2/content/{}", name(3)), sum(3)),
        ]
    );
}

#[test]
fn removing_the_last_file_leaves_an_empty_state() {
    let empty = Inventory::first(ID, change(&[1], &[]))
        .unwrap()
        .next(change(&[], &[1]))
        .unwrap();
    let written = text(&empty);

    let mut value: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(state(&mut value, "v2"), json!({}));
    assert_eq!(read(&written).unwrap(), empty);
    assert_eq!(empty.next(change(&[2], &[])).unwrap().head(), 3);
}

#[test]
fn content_added_again_gets_its_own_copy() {
    let again = NewFile {
        name: name(9),
        checksum: sum(1),
    };
    let inventory = Inventory::first(ID, change(&[1], &[]))
        .unwrap()
        .next(change(&[], &[1]))
        .unwrap()
        .next(Change {
            add: vec![again],
            ..change(&[], &[])
        })
        .unwrap();
    let written = text(&inventory);

    let mut value: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(
        value["manifest"],
        json!({
            sum(1).to_string(): [
                format!("v1/content/{}", name(1)),
                format!("v3/content/{}", name(9)),
            ],
        })
    );
    assert_eq!(
        state(&mut value, "v3"),
        json!({ sum(1).to_string(): [name(9).to_string()] })
    );
    assert_eq!(read(&written).unwrap(), inventory);
}

#[test]
fn reading_and_writing_gives_the_same_bytes() {
    let mut inventory = Inventory::first(ID, change(&[1], &[])).unwrap();
    for number in 2..=12 {
        inventory = inventory.next(change(&[number], &[number - 1])).unwrap();
    }
    let written = inventory.write().unwrap();

    let again = Inventory::read(&written.inventory, written.sidecar.as_bytes(), ID).unwrap();

    assert_eq!(again, inventory);
    assert_eq!(again.head(), 12);
    let rewritten = again.write().unwrap();
    assert_eq!(rewritten.inventory, written.inventory);
    assert_eq!(rewritten.sidecar, written.sidecar);
    let text = String::from_utf8(written.inventory).unwrap();
    assert!(text.find("\"v9\": {").unwrap() < text.find("\"v10\": {").unwrap());
}

#[test]
fn impossible_changes_are_rejected() {
    let good = sample();

    assert_eq!(code(good.next(change(&[], &[]))), "empty_change");
    assert_eq!(code(Inventory::first(ID, change(&[], &[]))), "empty_change");
    assert_eq!(
        code(Inventory::first(ID, change(&[1], &[2]))),
        "unknown_file"
    );
    assert_eq!(code(good.next(change(&[], &[9]))), "unknown_file");
    assert_eq!(code(good.next(change(&[], &[2]))), "unknown_file");
    assert_eq!(code(good.next(change(&[], &[1, 1]))), "unknown_file");
    for used in [1, 2, 3] {
        assert_eq!(code(good.next(change(&[used], &[]))), "duplicate_path");
    }
    assert_eq!(code(good.next(change(&[4, 4], &[]))), "duplicate_path");

    let longest = format!("urn:{}", "a".repeat(251));
    assert!(Inventory::first(&longest, change(&[1], &[])).is_ok());
    for bad in [
        "",
        "tesis",
        ":uuid",
        "urn:",
        "urn:uuid: 1",
        "urn:uuid:1\n",
        "urn:ñ",
        &format!("{longest}a"),
    ] {
        assert_eq!(
            code(Inventory::first(bad, change(&[1], &[]))),
            "invalid_id",
            "{bad:?}"
        );
    }
}

#[test]
fn nothing_over_the_limits_is_written() {
    let files = u32::try_from(MAX_FILES).unwrap();
    let versions = u32::try_from(MAX_VERSIONS).unwrap();
    let most: Vec<u32> = (1..=files).collect();
    let full = Inventory::first(ID, change(&most, &[])).unwrap();
    assert!(full.write().is_ok());
    assert_eq!(code(full.next(change(&[files + 1], &[]))), "too_many_files");

    let mut large = full;
    for number in 1..=25 {
        large = large.next(change(&[], &[number])).unwrap();
    }
    assert_eq!(code(large.write()), "too_large");

    let mut long = Inventory::first(ID, change(&[1], &[])).unwrap();
    for number in 2..=versions {
        long = if number % 2 == 0 {
            long.next(change(&[number], &[])).unwrap()
        } else {
            long.next(change(&[], &[number - 1])).unwrap()
        };
    }
    assert_eq!(long.head(), versions);
    assert_eq!(read(&text(&long)).unwrap(), long);
    assert_eq!(
        code(long.next(change(&[versions + 1], &[]))),
        "too_many_versions"
    );
}

#[test]
fn messages_are_fixed_texts() {
    let first = Inventory::first(ID, change(&[1, 2], &[])).unwrap();
    let last = first
        .next(change(&[3], &[]))
        .unwrap()
        .next(change(&[], &[1]))
        .unwrap()
        .next(change(&[4], &[2]))
        .unwrap();

    let value: Value = serde_json::from_str(&text(&last)).unwrap();
    let messages: Vec<&str> = ["v1", "v2", "v3", "v4"]
        .iter()
        .map(|version| value["versions"][version]["message"].as_str().unwrap())
        .collect();
    assert_eq!(
        messages,
        [
            "Create the object",
            "Add files",
            "Remove files",
            "Add and remove files",
        ]
    );

    for bad in [
        "",
        "Tesis de Ana Pérez",
        "Add files",
        "create the object",
        "Create the object ",
    ] {
        let text = edited(|value| value["versions"]["v1"]["message"] = json!(bad));
        assert_eq!(code(read(&text)), "invalid_message", "{bad:?}");
    }
}

#[test]
fn the_user_is_always_ateneo() {
    let value: Value = serde_json::from_str(&text(&sample())).unwrap();
    for version in ["v1", "v2"] {
        assert_eq!(
            value["versions"][version]["user"],
            json!({ "name": "Ateneo", "address": "https://github.com/ateneo-rs/ateneo" })
        );
    }

    for (field, bad) in [
        ("name", "Ana Pérez"),
        ("name", ""),
        ("address", "mailto:ana@example.org"),
        ("address", "https://github.com/ateneo-rs/ateneo/"),
        ("address", "https://example.org/ateneo"),
        ("address", ""),
    ] {
        let text = edited(|value| value["versions"]["v2"]["user"][field] = json!(bad));
        assert_eq!(code(read(&text)), "invalid_user", "{field} {bad:?}");
    }
}

#[test]
fn every_address_ever_used_can_be_read() {
    for known in ADDRESSES {
        let text = edited(|value| {
            for version in ["v1", "v2"] {
                value["versions"][version]["user"]["address"] = json!(known);
            }
        });
        assert_eq!(read(&text).unwrap(), sample(), "{known}");
    }
}

#[test]
fn removed_files_never_come_back() {
    let good = Inventory::first(ID, change(&[1], &[]))
        .unwrap()
        .next(change(&[], &[1]))
        .unwrap()
        .next(change(&[2], &[]))
        .unwrap();
    let written = text(&good);
    assert!(read(&written).is_ok());
    let mut value: Value = serde_json::from_str(&written).unwrap();
    let returned = json!([name(1).to_string()]);

    value["versions"]["v3"]["state"][sum(1).to_string()] = returned.clone();
    assert_eq!(code(read(&value.to_string())), "restored_file");

    value["versions"]["v3"]["state"] = json!({ sum(1).to_string(): returned });
    value["manifest"]
        .as_object_mut()
        .unwrap()
        .remove(&sum(2).to_string())
        .unwrap();
    assert_eq!(code(read(&value.to_string())), "restored_file");
}

#[test]
fn sidecars_have_a_fixed_format() {
    let good = text(&sample());
    let sum = Checksum::of(good.as_bytes()).to_string();
    let check = |sidecar: &str| Inventory::read(good.as_bytes(), sidecar.as_bytes(), ID);

    for valid in [
        format!("{sum} inventory.json\n"),
        format!("{sum} inventory.json"),
        format!("{sum}  inventory.json\n"),
        format!("{sum}\t \tinventory.json\n"),
    ] {
        assert!(check(&valid).is_ok(), "{valid:?}");
    }
    for bad in [
        String::new(),
        sum.clone(),
        format!("{sum}inventory.json"),
        format!("{sum} "),
        format!(" {sum} inventory.json"),
        format!("{sum} inventory.json\n\n"),
        format!("{sum} inventory.json\r\n"),
        format!("{sum} inventory.json "),
        format!("{sum} *inventory.json"),
        format!("{sum} otro.json"),
        format!("{sum}\ninventory.json"),
        format!("{} inventory.json", sum.to_uppercase()),
        format!("{} inventory.json", &sum[1..]),
    ] {
        assert_eq!(code(check(&bad)), "invalid_sidecar", "{bad:?}");
    }
    let not_text = Inventory::read(good.as_bytes(), &[0xff, 0xfe], ID);
    assert_eq!(code(not_text), "invalid_sidecar");
    let other = format!("{} inventory.json\n", Checksum::of(b""));
    assert_eq!(code(check(&other)), "checksum_mismatch");
}

#[test]
fn broken_json_is_rejected() {
    let good = text(&sample());
    assert!(read(&good).is_ok());
    assert!(read(good.trim_end()).is_ok());

    for bad in [
        String::new(),
        "{".to_string(),
        good[..good.len() / 2].to_string(),
        format!("{good}{{}}"),
        format!("{good}x"),
        format!("\u{feff}{good}"),
        good.replacen("\"head\"", "head", 1),
        good.replacen("\"v2\",", "\"v2\\ud800\",", 1),
    ] {
        let start: String = bad.chars().take(20).collect();
        assert_eq!(code(read(&bad)), "invalid_json", "{start:?}");
    }
    let deep = "[".repeat(100_000);
    assert_eq!(code(read(&deep)), "invalid_structure");
    let deep = good.replacen("\"v2\"", &format!("{{\"a\":{deep}"), 1);
    assert_eq!(code(read(&deep)), "invalid_structure");
    let fixity = good.replacen('{', &format!("{{\"fixity\": {},", "[".repeat(100_000)), 1);
    assert_eq!(code(read(&fixity)), "invalid_json");
    let mut not_utf8 = good.into_bytes();
    let at = not_utf8.iter().position(|byte| *byte == b'u').unwrap();
    not_utf8[at] = 0xff;
    assert_eq!(code(read_bytes(&not_utf8)), "invalid_json");
}

#[test]
fn every_required_key_must_be_present() {
    for (parent, keys) in [
        (
            "",
            &[
                "id",
                "type",
                "digestAlgorithm",
                "head",
                "manifest",
                "versions",
            ][..],
        ),
        ("/versions/v1", &["created", "message", "user", "state"]),
        ("/versions/v2/user", &["name", "address"]),
    ] {
        for key in keys {
            let text = edited(|value| {
                let parent = value.pointer_mut(parent).unwrap().as_object_mut().unwrap();
                assert!(parent.remove(*key).is_some());
            });
            assert_eq!(code(read(&text)), "invalid_structure", "{parent}/{key}");
        }
    }
}

#[test]
fn unknown_keys_are_rejected() {
    for parent in ["", "/versions/v1", "/versions/v2/user"] {
        for key in ["extra", "ID", "Head"] {
            let text = edited(|value| value.pointer_mut(parent).unwrap()[key] = json!("x"));
            assert_eq!(code(read(&text)), "invalid_structure", "{parent}/{key}");
        }
    }
    for fixity in [json!({}), json!({ "md5": {} }), Value::Null] {
        let text = edited(|value| value["fixity"] = fixity.clone());
        assert_eq!(code(read(&text)), "unsupported_fixity", "{fixity}");
    }
}

#[test]
fn repeated_keys_are_rejected() {
    for (from, expected) in [
        ("\"head\": \"v2\",", "invalid_structure"),
        (
            "\"created\": \"2026-09-21T14:13:20Z\",",
            "invalid_structure",
        ),
        ("\"name\": \"Ateneo\",", "invalid_structure"),
    ] {
        let text = replaced(from, &format!("{from} {from}"));
        assert_eq!(code(read(&text)), expected, "{from}");
    }

    let version = replaced("\"v1\": {", "\"v2\": {");
    assert_eq!(code(read(&version)), "duplicate_key");

    let digest = format!("\"{}\": [", sum(1));
    let manifest = replaced(&digest, &format!("{digest} ], {digest}"));
    assert_eq!(code(read(&manifest)), "empty_list");
    let path = format!("\"v1/content/{}\"", name(1));
    let manifest = replaced(&digest, &format!("{digest} {path} ], {digest}"));
    assert_eq!(code(read(&manifest)), "duplicate_key");

    let good = text(&sample());
    let (head, versions) = good.split_once("\"versions\"").unwrap();
    let repeated = format!("{digest} \"{}\" ], {digest}", name(1));
    let state = format!(
        "{head}\"versions\"{}",
        versions.replacen(&digest, &repeated, 1)
    );
    assert_eq!(code(read(&state)), "duplicate_key");
}

#[test]
fn wrong_types_are_rejected() {
    let object = |value: &mut Value, at: &str, new: Value| *value.pointer_mut(at).unwrap() = new;
    let digest = sum(1);
    let manifest = format!("/manifest/{digest}");
    let files = format!("/versions/v2/state/{digest}");

    for (at, wrong) in [
        ("/id", json!(1)),
        ("/head", json!(2)),
        ("/head", Value::Null),
        ("/manifest", json!([])),
        ("/manifest", Value::Null),
        ("/versions", json!([])),
        ("/versions/v1", json!("v1")),
        ("/versions/v1/created", json!(START)),
        ("/versions/v1/message", Value::Null),
        ("/versions/v1/user", Value::Null),
        ("/versions/v1/user", json!("Ateneo")),
        ("/versions/v1/state", json!([])),
        (manifest.as_str(), json!("v1/content/a.pdf")),
        (manifest.as_str(), json!([1])),
        (files.as_str(), json!({})),
        (files.as_str(), json!([null])),
    ] {
        let text = edited(|value| object(value, at, wrong.clone()));
        assert_eq!(code(read(&text)), "invalid_structure", "{at} {wrong}");
    }

    let user = json!(["Ateneo", "https://github.com/ateneo-rs/ateneo"]);
    let text = edited(|value| value["versions"]["v1"]["user"] = user.clone());
    assert_eq!(code(read(&text)), "invalid_structure");
    let text = edited(|value| {
        let version = value["versions"]["v1"].clone();
        value["versions"]["v1"] = json!([
            version["created"],
            version["message"],
            version["user"],
            version["state"]
        ]);
    });
    assert_eq!(code(read(&text)), "invalid_structure");
    for whole in ["[]", "null", "1", "\"v1\""] {
        assert_eq!(code(read(whole)), "invalid_structure", "{whole}");
    }
}

#[test]
fn the_header_has_fixed_values() {
    for (key, bad, expected) in [
        ("id", json!(ID.replace('1', "2")), "wrong_id"),
        ("id", json!(ID.to_uppercase()), "wrong_id"),
        (
            "type",
            json!("https://ocfl.io/1.0/spec/#inventory"),
            "unsupported_type",
        ),
        ("type", json!("inventory"), "unsupported_type"),
        ("digestAlgorithm", json!("sha256"), "unsupported_algorithm"),
        ("digestAlgorithm", json!("SHA512"), "unsupported_algorithm"),
    ] {
        let text = edited(|value| value[key] = bad.clone());
        assert_eq!(code(read(&text)), expected, "{key} {bad}");
    }

    assert!(read(&edited(|value| value["contentDirectory"] = json!("content"))).is_ok());
    for (bad, expected) in [
        (json!("stuff"), "unsupported_content_directory"),
        (json!(".."), "unsupported_content_directory"),
        (json!("a/b"), "unsupported_content_directory"),
        (json!(""), "unsupported_content_directory"),
        (Value::Null, "invalid_structure"),
    ] {
        let text = edited(|value| value["contentDirectory"] = bad.clone());
        assert_eq!(code(read(&text)), expected, "{bad}");
    }
}

#[test]
fn versions_go_from_one_to_the_head() {
    let rename = |to: &str| {
        edited(|value| {
            let versions = value["versions"].as_object_mut().unwrap();
            let last = versions.remove("v2").unwrap();
            versions.insert(to.to_string(), last);
        })
    };

    for bad in [
        "2",
        "V2",
        "v",
        "v0",
        "v02",
        "v+2",
        "v-2",
        "v2 ",
        " v2",
        "v2.0",
        "v٢",
        "v4294967296",
    ] {
        assert_eq!(code(read(&rename(bad))), "invalid_version_name", "{bad:?}");
    }
    for gap in ["v3", "v4294967295"] {
        assert_eq!(code(read(&rename(gap))), "missing_version", "{gap}");
    }
    let without_first = edited(|value| {
        value["versions"].as_object_mut().unwrap().remove("v1");
    });
    assert_eq!(code(read(&without_first)), "missing_version");
    let none = edited(|value| value["versions"] = json!({}));
    assert_eq!(code(read(&none)), "missing_version");
    for head in ["v1", "v3", "v02", "2", "", "V2"] {
        let text = edited(|value| value["head"] = json!(head));
        assert_eq!(code(read(&text)), "wrong_head", "{head:?}");
    }
}

#[test]
fn dates_are_real_and_in_utc() {
    for (seconds, expected) in [
        (0, "1970-01-01T00:00:00Z"),
        (951_782_400, "2000-02-29T00:00:00Z"),
        (START, "2026-09-21T14:13:20Z"),
        (1_798_761_599, "2026-12-31T23:59:59Z"),
        (4_107_542_400, "2100-03-01T00:00:00Z"),
        (253_402_300_799, "9999-12-31T23:59:59Z"),
    ] {
        let date = Timestamp::from_unix(seconds).unwrap();
        assert_eq!(date.to_string(), expected);
        assert_eq!(Timestamp::parse(expected).unwrap(), date);
    }
    for seconds in [-1, 253_402_300_800, i64::MIN, i64::MAX] {
        assert_eq!(code(Timestamp::from_unix(seconds)), "invalid_date");
    }

    for bad in [
        "",
        "2026-09-21",
        "2026-09-21T14:13Z",
        "2026-09-21T14:13:20",
        "2026-09-21 14:13:20Z",
        "2026-09-21t14:13:20z",
        "2026-09-21T14:13:20.5Z",
        "2026-09-21T14:13:20-05:00",
        "2026-09-21T14:13:20Z\n",
        "2026-02-29T00:00:00Z",
        "2100-02-29T00:00:00Z",
        "2026-02-30T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "2026-00-10T00:00:00Z",
        "2026-13-10T00:00:00Z",
        "2026-01-00T00:00:00Z",
        "2026-01-01T24:00:00Z",
        "2026-01-01T00:60:00Z",
        "2026-01-01T00:00:60Z",
        "1969-12-31T23:59:59Z",
        "+026-01-01T00:00:00Z",
        "2026-+1-01T00:00:00Z",
        "2026-01-01T00:00:0ñ",
    ] {
        assert_eq!(code(Timestamp::parse(bad)), "invalid_date", "{bad:?}");
    }
    let text = edited(|value| value["versions"]["v1"]["created"] = json!("2026-02-30T00:00:00Z"));
    assert_eq!(code(read(&text)), "invalid_date");
}

#[test]
fn content_paths_have_only_the_shape_of_ateneo() {
    let hex = "ab".repeat(16);
    for bad in [
        String::new(),
        "tesis.pdf".to_string(),
        "v1/content/tesis.pdf".to_string(),
        format!("/v1/content/{hex}.pdf"),
        format!("../v1/content/{hex}.pdf"),
        format!("v1/content/../{hex}.pdf"),
        format!("v1/content/./{hex}.pdf"),
        format!("v1/content//{hex}.pdf"),
        format!("v1/content/{hex}.pdf/"),
        format!("v1/content/a/{hex}.pdf"),
        format!("v1/other/{hex}.pdf"),
        format!("v1/{hex}.pdf"),
        format!("v1\\content\\{hex}.pdf"),
        format!("C:\\v1\\content\\{hex}.pdf"),
        format!("v1/content/{hex}.pdf:x"),
        format!("v1/content/{hex}.pdf\u{0}"),
        format!("v1/content/{hex}.PDF"),
        format!("v1/content/{hex}."),
        format!("v1/content/{hex}"),
        format!("v1/content/{}.pdf", hex.to_uppercase()),
        format!("v1/content/{}.pdf", &hex[1..]),
        format!("v1/content/{hex}0.pdf"),
        format!("v0/content/{hex}.pdf"),
        format!("v01/content/{hex}.pdf"),
        format!("v+1/content/{hex}.pdf"),
        format!("v3/content/{hex}.pdf"),
        format!("v1001/content/{hex}.pdf"),
    ] {
        let text = edited(|value| {
            value["manifest"][sum(1).to_string()] = json!([bad]);
        });
        assert_eq!(code(read(&text)), "invalid_content_path", "{bad:?}");
    }

    for repeated in [
        json!([
            format!("v1/content/{}", name(1)),
            format!("v1/content/{}", name(1))
        ]),
        json!([
            format!("v1/content/{}", name(1)),
            format!("v2/content/{}", name(1))
        ]),
        json!([
            format!("v1/content/{}", name(1)),
            format!("v1/content/{}", name(2))
        ]),
    ] {
        let text = edited(|value| value["manifest"][sum(1).to_string()] = repeated.clone());
        assert_eq!(code(read(&text)), "duplicate_path", "{repeated}");
    }
}

#[test]
fn logical_paths_are_names_of_ateneo() {
    let hex = "ab".repeat(16);
    for bad in [
        String::new(),
        "Tesis de Ana Pérez.pdf".to_string(),
        "tesis.pdf".to_string(),
        format!("v1/content/{}", name(1)),
        format!("a/{hex}.pdf"),
        format!("/{hex}.pdf"),
        format!("../{hex}.pdf"),
        format!("{hex}.pdf/"),
        format!("{hex}.PDF"),
        format!("{hex}\\.pdf"),
        format!("{hex}.pdf\n"),
        format!("{hex}.tesis de ana"),
        hex.clone(),
    ] {
        let text = edited(|value| {
            value["versions"]["v1"]["state"][sum(1).to_string()] = json!([bad]);
        });
        assert_eq!(code(read(&text)), "invalid_logical_path", "{bad:?}");
    }

    let twice = json!([name(1).to_string(), name(1).to_string()]);
    let text = edited(|value| {
        value["versions"]["v1"]["state"][sum(1).to_string()] = twice.clone();
    });
    assert_eq!(code(read(&text)), "duplicate_path");
}

#[test]
fn the_state_and_the_manifest_agree() {
    let (one, two, three) = (sum(1).to_string(), sum(2).to_string(), sum(3).to_string());
    let good_name = |number: u32| json!([name(number).to_string()]);

    let unknown_digest = edited(|value| {
        value["versions"]["v1"]["state"][sum(9).to_string()] = good_name(9);
    });
    let unknown_name = edited(|value| {
        value["versions"]["v1"]["state"][&one] = good_name(9);
    });
    let other_digest = edited(|value| {
        value["versions"]["v1"]["state"][&one] = good_name(2);
    });
    let too_early = edited(|value| {
        value["versions"]["v1"]["state"][&three] = good_name(3);
    });
    for text in [unknown_digest, unknown_name, other_digest, too_early] {
        assert_eq!(code(read(&text)), "missing_content");
    }

    let unused = edited(|value| {
        value["manifest"][sum(9).to_string()] = json!([format!("v1/content/{}", name(9))]);
    });
    let not_in_its_version = edited(|value| {
        let state = &mut value["versions"]["v1"]["state"];
        state.as_object_mut().unwrap().remove(&two).unwrap();
        value["versions"]["v2"]["state"][&two] = good_name(2);
    });
    for text in [unused, not_in_its_version] {
        assert_eq!(code(read(&text)), "unused_content");
    }

    for at in [
        format!("/manifest/{one}"),
        format!("/versions/v1/state/{one}"),
    ] {
        let text = edited(|value| *value.pointer_mut(&at).unwrap() = json!([]));
        assert_eq!(code(read(&text)), "empty_list", "{at}");
    }
    for parent in ["/manifest", "/versions/v1/state"] {
        for bad in [one.to_uppercase(), one[1..].to_string(), "x".to_string()] {
            let text = edited(|value| {
                value.pointer_mut(parent).unwrap()[&bad] = good_name(9);
            });
            assert_eq!(code(read(&text)), "invalid_checksum", "{parent} {bad}");
        }
    }

    let same = Inventory::first(ID, change(&[1], &[])).unwrap();
    let mut value: Value = serde_json::from_str(&text(&same)).unwrap();
    value["versions"]["v2"] = value["versions"]["v1"].clone();
    value["head"] = json!("v2");
    assert_eq!(code(read(&value.to_string())), "empty_change");
}

#[test]
fn reading_has_limits() {
    let mut full = text(&sample());
    full.push_str(&" ".repeat(MAX_INVENTORY_BYTES - full.len()));
    assert!(read(&full).is_ok());
    full.push(' ');
    assert_eq!(code(read(&full)), "too_large");

    let good = text(&sample());
    let sum_text = Checksum::of(good.as_bytes()).to_string();
    let spaces = MAX_SIDECAR_BYTES - sum_text.len() - "inventory.json".len();
    let longest = format!("{sum_text}{}inventory.json", " ".repeat(spaces));
    assert!(Inventory::read(good.as_bytes(), longest.as_bytes(), ID).is_ok());
    let longer = format!("{sum_text}{}inventory.json", " ".repeat(spaces + 1));
    let result = Inventory::read(good.as_bytes(), longer.as_bytes(), ID);
    assert_eq!(code(result), "invalid_sidecar");

    let versions = edited(|value| {
        let last = value["versions"]["v2"].clone();
        for number in 3..=MAX_VERSIONS + 1 {
            value["versions"][format!("v{number}")] = last.clone();
        }
    });
    assert_eq!(code(read(&versions)), "too_many_versions");

    let files = u32::try_from(MAX_FILES).unwrap();
    let paths: Vec<String> = (1..=files + 1)
        .map(|number| format!("v1/content/{}", name(number)))
        .collect();
    let one_list = edited(|value| value["manifest"] = json!({ sum(1).to_string(): paths }));
    assert_eq!(code(read(&one_list)), "too_many_files");
    let many_lists = edited(|value| {
        for (number, path) in (1..).zip(&paths) {
            value["manifest"][sum(number).to_string()] = json!([path]);
        }
    });
    assert_eq!(code(read(&many_lists)), "too_many_files");
    let two_lists = edited(|value| {
        let (left, right) = paths.split_at(600);
        value["manifest"] = json!({ sum(1).to_string(): left, sum(2).to_string(): right });
    });
    assert_eq!(code(read(&two_lists)), "too_many_files");
    let names: Vec<String> = (1..=files + 1).map(|n| name(n).to_string()).collect();
    let state = edited(|value| {
        value["versions"]["v1"]["state"] = json!({ sum(1).to_string(): names });
    });
    assert_eq!(code(read(&state)), "too_many_files");
}

#[test]
fn errors_are_unique_codes_without_data() {
    let all = [
        OcflError::TooLarge,
        OcflError::TooManyVersions,
        OcflError::TooManyFiles,
        OcflError::InvalidSidecar,
        OcflError::ChecksumMismatch,
        OcflError::InvalidJson,
        OcflError::InvalidStructure,
        OcflError::DuplicateKey,
        OcflError::EmptyList,
        OcflError::InvalidId,
        OcflError::WrongId,
        OcflError::UnsupportedType,
        OcflError::UnsupportedAlgorithm,
        OcflError::UnsupportedContentDirectory,
        OcflError::UnsupportedFixity,
        OcflError::InvalidVersionName,
        OcflError::MissingVersion,
        OcflError::WrongHead,
        OcflError::InvalidDate,
        OcflError::InvalidMessage,
        OcflError::InvalidUser,
        OcflError::InvalidChecksum,
        OcflError::InvalidExtension,
        OcflError::InvalidContentPath,
        OcflError::InvalidLogicalPath,
        OcflError::DuplicatePath,
        OcflError::MissingContent,
        OcflError::UnusedContent,
        OcflError::RestoredFile,
        OcflError::EmptyChange,
        OcflError::UnknownFile,
    ];
    let codes: BTreeSet<&str> = all.iter().map(OcflError::code).collect();
    assert_eq!(codes.len(), all.len());
    for error in &all {
        let code = error.code();
        assert!(code.len() <= 100);
        assert!(
            code.split('_')
                .all(|word| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase())),
            "{code}"
        );
        assert_eq!(error.to_string(), code);
    }

    for text in [
        edited(|value| value["id"] = json!("secreto")),
        edited(|value| value["secreto"] = json!("secreto")),
        edited(|value| value["head"] = json!(["secreto"])),
        edited(|value| value["manifest"][sum(1).to_string()] = json!(["secreto"])),
        edited(|value| value["versions"]["v1"]["message"] = json!("secreto")),
        replaced("\"head\"", "secreto"),
    ] {
        let error = read(&text).unwrap_err();
        assert!(std::error::Error::source(&error).is_none());
        assert!(!format!("{error} {error:?}").contains("secreto"));
    }
}
