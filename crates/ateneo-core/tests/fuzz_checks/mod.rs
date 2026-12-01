// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;

use ateneo_core::config::{
    self, Config, DatabaseParts, ENV_DATA_DIR, ENV_DATABASE_MAX_CONNECTIONS, ENV_DATABASE_URL,
    ENV_DOMAIN, ENV_PORT, FileKey, NewConfig,
};

const PATH: &str = "ateneo.toml";
const SCHEME: &str = "postgres://";
const VARIABLES: [&str; 5] = [
    ENV_DOMAIN,
    ENV_PORT,
    ENV_DATA_DIR,
    ENV_DATABASE_URL,
    ENV_DATABASE_MAX_CONNECTIONS,
];

fn fields(data: &[u8]) -> Vec<String> {
    data.split(|byte| *byte == 0)
        .map(|field| String::from_utf8_lossy(field).into_owned())
        .collect()
}

fn reads_files(text: &str) -> bool {
    text.parse::<toml::Table>().is_ok_and(|table| {
        table
            .get("database")
            .and_then(toml::Value::as_table)
            .is_some_and(|database| database.contains_key("url_file"))
    })
}

fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

pub fn config_toml(data: &[u8]) {
    let fields = fields(data);
    let Some((text, values)) = fields.split_first() else {
        return;
    };
    if reads_files(text) {
        return;
    }
    let env = |name: &str| {
        VARIABLES
            .iter()
            .position(|variable| *variable == name)
            .and_then(|index| values.get(index))
            .cloned()
    };
    let Ok(config) = Config::from_toml(Path::new(PATH), text, env) else {
        return;
    };

    assert_eq!(
        config::validate_domain(&config.domain).ok().as_deref(),
        Some(config.domain.as_str())
    );
    assert_ne!(config.port, 0);
    assert_ne!(config.database.max_connections, 0);
    let url = &config.database.url;
    assert!(
        url.starts_with("postgres://") || url.starts_with("postgresql://"),
        "{url}"
    );
    assert_eq!(url.trim(), url);
    assert!(!format!("{:?}", config.database).contains(url.as_str()));
}

pub fn config_set(data: &[u8]) {
    let fields = fields(data);
    let [text, key, raw, ..] = fields.as_slice() else {
        return;
    };
    let Some(index) = key.bytes().next() else {
        return;
    };
    let key = FileKey::ALL[usize::from(index) % FileKey::ALL.len()];
    let path = Path::new(PATH);
    let Ok(edit) = config::prepare_edit(path, text, key, raw) else {
        return;
    };

    assert_eq!(
        config::current_value(path, edit.contents(), key).unwrap(),
        Some(edit.new.clone()),
        "{}",
        edit.contents()
    );
    for other in FileKey::ALL.into_iter().filter(|other| *other != key) {
        assert_eq!(
            config::current_value(path, edit.contents(), other).unwrap(),
            config::current_value(path, text, other).unwrap(),
            "{} cambió al editar {}:\n{}",
            other.name(),
            key.name(),
            edit.contents()
        );
    }
}

pub fn database_url(data: &[u8]) {
    let fields = fields(data);
    if let Some(raw) = fields.first() {
        let _ = config::redact_url(raw);
        let _ = config::validate_database_url(raw);
    }
    let [host, port, user, password, database, domain, ..] = fields.as_slice() else {
        return;
    };
    let (Ok(host), Ok(port), Ok(user), Ok(database)) = (
        config::validate_host(host),
        config::validate_port(port),
        config::validate_name("database.user", user),
        config::validate_name("database.name", database),
    ) else {
        return;
    };
    let parts = DatabaseParts {
        host,
        port,
        user,
        password: password.clone(),
        database,
    };
    let url = parts.to_url();

    assert_eq!(
        config::validate_database_url(&url).ok().as_deref(),
        Some(url.as_str())
    );

    let redacted = config::redact_url(&url);
    if parts.password.is_empty() {
        assert_eq!(redacted, url);
    } else {
        let rest = url.strip_prefix(SCHEME).unwrap();
        let (user, after) = rest.split_once(':').unwrap();
        let (secret, tail) = after.split_once('@').unwrap();
        assert_eq!(secret, percent_encode(&parts.password));
        assert_eq!(redacted, format!("{SCHEME}{user}:***@{tail}"));
    }

    let Ok(domain) = config::validate_domain(domain) else {
        return;
    };
    let toml = NewConfig {
        domain: domain.clone(),
        database_url: Some(url.clone()),
    }
    .to_toml();
    let config = Config::from_toml(Path::new(PATH), &toml, |_| None).unwrap();
    assert_eq!(config.domain, domain);
    assert_eq!(config.database.url, url);
}
