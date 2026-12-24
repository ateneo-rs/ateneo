// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod fuzz_checks;

use std::fs;
use std::path::Path;

type Check = fn(&[u8]);

const TARGETS: [(&str, Check); 3] = [
    ("config_toml", fuzz_checks::config_toml),
    ("config_set", fuzz_checks::config_set),
    ("database_url", fuzz_checks::database_url),
];

fn input(fields: &[&str]) -> Vec<u8> {
    fields.join("\0").into_bytes()
}

#[test]
fn every_saved_fuzz_input_passes_its_check() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fuzz_regressions");
    let mut checked = 0;
    for (target, check) in TARGETS {
        let Ok(entries) = fs::read_dir(root.join(target)) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            println!("{}", path.display());
            check(&fs::read(&path).unwrap());
            checked += 1;
        }
    }
    assert!(checked > 0, "no hay entradas en {}", root.display());
}

#[test]
fn a_complete_config_with_variables_passes() {
    fuzz_checks::config_toml(&input(&[
        "domain = \"demo.edu\"\nport = 8080\n[database]\nurl = \"postgres://a:b@127.0.0.1/c\"\n",
        "",
        "8081",
        "",
        " postgresql://x@h/d ",
        "4",
    ]));
}

#[test]
fn repeated_tables_and_empty_values_pass() {
    fuzz_checks::config_toml(b"[database]\n[database]\n");
    fuzz_checks::config_toml(b"domain = \"\"\n[database]\nurl = \"\"\n");
    fuzz_checks::config_toml(&input(&["", "demo.edu", "", "", "postgres://u:p@h/d"]));
}

#[test]
fn url_file_is_not_followed() {
    fuzz_checks::config_toml(b"domain = \"demo.edu\"\n[database]\nurl_file = \"/dev/zero\"\n");
}

#[test]
fn config_set_on_every_option_keeps_the_others() {
    let text = "domain = \"demo.edu\"\nport = 8080\n[database]\nurl_file = \"/run/secrets/db\"\nmax_connections = 5\n";
    let values = ["otro.edu", "9090", "datos2", "postgres://u:p@h/d", "7"];
    for (index, value) in ["\u{0}", "\u{1}", "\u{2}", "\u{3}", "\u{4}"]
        .iter()
        .zip(values)
    {
        fuzz_checks::config_set(&input(&[text, index, value]));
    }
}

#[test]
fn config_set_with_dotted_and_inline_tables() {
    for text in [
        "database.max_connections = 5\n",
        "database = { max_connections = 5 }\n",
        "",
    ] {
        for index in ["\u{0}", "\u{1}", "\u{2}", "\u{3}", "\u{4}"] {
            fuzz_checks::config_set(&input(&[text, index, "postgres://u:p@h/d"]));
        }
    }
}

#[test]
fn a_password_with_reserved_characters_is_redacted() {
    fuzz_checks::database_url(&input(&[
        "127.0.0.1",
        "5432",
        "ateneo",
        "p@ss:w/rd?#%",
        "ateneo",
        "demo.edu",
    ]));
    fuzz_checks::database_url(&input(&[
        "::1",
        "5432",
        "us:er",
        "clave",
        "base de datos",
        "demo.edu",
    ]));
    fuzz_checks::database_url(&input(&[
        "localhost",
        "5432",
        "ateneo",
        "",
        "ateneo",
        "demo.edu",
    ]));
}

#[test]
fn raw_urls_never_panic() {
    for raw in [
        "postgres://",
        "postgres://@",
        "postgres://u:p@",
        "postgres://u:pa/ss@h/d",
        "://:@",
        "ñ://ü:é@ö",
    ] {
        fuzz_checks::database_url(raw.as_bytes());
    }
}
