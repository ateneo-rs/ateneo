// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, Table, Value, value};
use zeroize::Zeroizing;

use super::{
    ConfigError, DEFAULT_DATA_DIR, DEFAULT_MAX_CONNECTIONS, DEFAULT_PORT, ENV_DATA_DIR,
    ENV_DATABASE_MAX_CONNECTIONS, ENV_DATABASE_URL, ENV_DOMAIN, ENV_PORT, InvalidReason,
    parse_file, validate_data_dir, validate_database_url, validate_domain,
    validate_max_connections, validate_port,
};
use crate::auth::keys::EncryptionKey;

const DATABASE: &str = "database";
const URL_FILE: &str = "url_file";
const ENCRYPTION: &str = "encryption";
const KEY_ID: &str = "key_id";
const KEY: &str = "key";

pub const FIRST_KEY_ID: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKey {
    Domain,
    Port,
    DataDir,
    DatabaseUrl,
    DatabaseMaxConnections,
}

impl FileKey {
    pub const ALL: [FileKey; 5] = [
        FileKey::Domain,
        FileKey::Port,
        FileKey::DataDir,
        FileKey::DatabaseUrl,
        FileKey::DatabaseMaxConnections,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Domain => "domain",
            Self::Port => "port",
            Self::DataDir => "data_dir",
            Self::DatabaseUrl => "database.url",
            Self::DatabaseMaxConnections => "database.max_connections",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.name() == name)
    }

    pub fn env_var(self) -> &'static str {
        match self {
            Self::Domain => ENV_DOMAIN,
            Self::Port => ENV_PORT,
            Self::DataDir => ENV_DATA_DIR,
            Self::DatabaseUrl => ENV_DATABASE_URL,
            Self::DatabaseMaxConnections => ENV_DATABASE_MAX_CONNECTIONS,
        }
    }

    pub fn is_secret(self) -> bool {
        matches!(self, Self::DatabaseUrl)
    }

    fn table(self) -> Option<&'static str> {
        match self {
            Self::DatabaseUrl | Self::DatabaseMaxConnections => Some(DATABASE),
            _ => None,
        }
    }

    fn field(self) -> &'static str {
        match self {
            Self::Domain => "domain",
            Self::Port => "port",
            Self::DataDir => "data_dir",
            Self::DatabaseUrl => "url",
            Self::DatabaseMaxConnections => "max_connections",
        }
    }

    fn default_value(self) -> Option<String> {
        match self {
            Self::Port => Some(DEFAULT_PORT.to_string()),
            Self::DataDir => Some(DEFAULT_DATA_DIR.to_string()),
            Self::DatabaseMaxConnections => Some(DEFAULT_MAX_CONNECTIONS.to_string()),
            Self::Domain | Self::DatabaseUrl => None,
        }
    }

    fn parse(self, raw: &str) -> Result<(Value, String), ConfigError> {
        Ok(match self {
            Self::Domain => {
                let domain = validate_domain(raw)?;
                (Value::from(domain.as_str()), domain)
            }
            Self::Port => {
                let port = validate_port(raw)?;
                (Value::from(i64::from(port)), port.to_string())
            }
            Self::DataDir => {
                let dir = validate_data_dir(raw)?.to_string_lossy().into_owned();
                (Value::from(dir.as_str()), dir)
            }
            Self::DatabaseUrl => {
                let url = validate_database_url(raw)?;
                (Value::from(url.as_str()), url)
            }
            Self::DatabaseMaxConnections => {
                let max = validate_max_connections(raw)?;
                (Value::from(i64::from(max)), max.to_string())
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewConfig {
    pub domain: String,
    pub database_url: Option<String>,
}

impl NewConfig {
    pub fn to_toml(&self) -> String {
        let mut doc = DocumentMut::new();
        set(&mut doc, "domain", value(self.domain.as_str()));
        set(&mut doc, "port", value(i64::from(DEFAULT_PORT)));
        set(&mut doc, "data_dir", value(DEFAULT_DATA_DIR));
        let mut database = Table::new();
        if let Some(url) = &self.database_url {
            set(&mut database, "url", value(url.as_str()));
        }
        set(
            &mut database,
            "max_connections",
            value(i64::from(DEFAULT_MAX_CONNECTIONS)),
        );
        set(&mut doc, DATABASE, Item::Table(database));
        doc.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub key: FileKey,
    pub old: Option<String>,
    pub new: String,
    contents: String,
}

impl Edit {
    pub fn contents(&self) -> &str {
        &self.contents
    }

    pub fn changes(&self) -> bool {
        self.old.as_deref() != Some(self.new.as_str())
    }
}

pub fn current_value(path: &Path, text: &str, key: FileKey) -> Result<Option<String>, ConfigError> {
    let doc = parse_document(path, text)?;
    Ok(current(&doc, key).or_else(|| key.default_value()))
}

pub fn prepare_edit(path: &Path, text: &str, key: FileKey, raw: &str) -> Result<Edit, ConfigError> {
    let mut doc = parse_document(path, text)?;

    let old = current(&doc, key).or_else(|| key.default_value());
    let (item, new) = key.parse(raw)?;

    match key.table() {
        Some(table) => {
            let entry = doc
                .entry(table)
                .or_insert_with(|| Item::Table(Table::new()));
            entry[key.field()] = Item::Value(item);
            if key == FileKey::DatabaseUrl
                && let Some(table) = entry.as_table_like_mut()
            {
                table.remove(URL_FILE);
            }
        }
        None => set(&mut doc, key.field(), Item::Value(item)),
    }

    let contents = doc.to_string();
    parse_file(path, &contents)?;
    Ok(Edit {
        key,
        old,
        new,
        contents,
    })
}

pub fn encryption_key(path: &Path) -> Result<Option<EncryptionKey>, ConfigError> {
    let Some(text) = read_optional(path)? else {
        return Ok(None);
    };
    read_key(&parse_document(path, &text)?)
}

pub fn ensure_encryption_key(path: &Path) -> Result<EncryptionKey, ConfigError> {
    let text = read_optional(path)?;
    let mut doc = match &text {
        Some(text) => parse_document(path, text)?,
        None => DocumentMut::new(),
    };
    if let Some(key) = read_key(&doc)? {
        return Ok(key);
    }
    let key =
        EncryptionKey::generate(FIRST_KEY_ID).map_err(|source| ConfigError::Random { source })?;
    let mut table = Table::new();
    set(&mut table, KEY_ID, value(i64::from(key.id())));
    set(&mut table, KEY, value(key.to_base64().as_str()));
    set(&mut doc, ENCRYPTION, Item::Table(table));
    let contents = Zeroizing::new(doc.to_string());
    match text {
        Some(_) => replace(path, &contents)?,
        None => create_new(path, &contents)?,
    }
    Ok(key)
}

fn read_optional(path: &Path) -> Result<Option<Zeroizing<String>>, ConfigError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(Zeroizing::new(text))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ConfigError::Read {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn read_key(doc: &DocumentMut) -> Result<Option<EncryptionKey>, ConfigError> {
    let Some(table) = doc.get(ENCRYPTION) else {
        return Ok(None);
    };
    let id = table
        .get(KEY_ID)
        .and_then(Item::as_integer)
        .and_then(|id| u32::try_from(id).ok())
        .filter(|id| *id >= FIRST_KEY_ID && i32::try_from(*id).is_ok())
        .ok_or(ConfigError::Invalid {
            key: "encryption.key_id",
            reason: InvalidReason::KeyId,
        })?;
    let key = table
        .get(KEY)
        .and_then(Item::as_str)
        .and_then(|text| EncryptionKey::from_base64(id, text))
        .ok_or(ConfigError::Invalid {
            key: "encryption.key",
            reason: InvalidReason::NotAKey,
        })?;
    Ok(Some(key))
}

fn parse_document(path: &Path, text: &str) -> Result<DocumentMut, ConfigError> {
    parse_file(path, text)?;
    text.parse().map_err(|source| ConfigError::Syntax {
        path: path.to_path_buf(),
        source: Box::new(source),
    })
}

fn set(table: &mut Table, key: &str, item: Item) {
    *table.entry(key).or_insert(Item::None) = item;
}

fn current(doc: &DocumentMut, key: FileKey) -> Option<String> {
    let item = match key.table() {
        Some(table) => doc.get(table)?.get(key.field())?,
        None => doc.get(key.field())?,
    };
    let value = item.as_value()?;
    value
        .as_str()
        .map(str::to_string)
        .or_else(|| value.as_integer().map(|n| n.to_string()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileAccess {
    Private,
    #[cfg(windows)]
    Open {
        readers: Vec<Reader>,
        user: String,
    },
    #[cfg(unix)]
    Open {
        mode: u32,
    },
}

#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reader {
    pub name: String,
    pub sid: String,
}

pub fn file_access(path: &Path) -> io::Result<Option<FileAccess>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    access(path).map(Some)
}

#[cfg(windows)]
fn access(path: &Path) -> io::Result<FileAccess> {
    super::acl::access(path)
}

#[cfg(unix)]
#[expect(
    clippy::verbose_bit_mask,
    reason = "0o077 reads as the permissions of group and others"
)]
fn access(path: &Path) -> io::Result<FileAccess> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)?.permissions().mode() & 0o777;
    Ok(if mode & 0o077 == 0 {
        FileAccess::Private
    } else {
        FileAccess::Open { mode }
    })
}

pub fn create_new(path: &Path, contents: &str) -> Result<(), ConfigError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    private(&mut options);
    let file = match options.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            return Err(ConfigError::AlreadyExists {
                path: path.to_path_buf(),
            });
        }
        Err(source) => return Err(write_error(path, source)),
    };
    #[cfg(windows)]
    if let Err(source) = super::acl::protect(&file) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(protect_error(path, source));
    }
    if let Err(source) = fill(file, contents) {
        let _ = fs::remove_file(path);
        return Err(write_error(path, source));
    }
    Ok(())
}

pub fn replace(path: &Path, contents: &str) -> Result<(), ConfigError> {
    let temp = temp_path(path);
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    private(&mut options);
    let file = match options.open(&temp) {
        Ok(file) => file,
        Err(source) => {
            let _ = fs::remove_file(&temp);
            return Err(write_error(path, source));
        }
    };
    #[cfg(windows)]
    if let Err(source) = super::acl::protect(&file) {
        drop(file);
        let _ = fs::remove_file(&temp);
        return Err(protect_error(path, source));
    }
    if let Err(source) = fill(file, contents).and_then(|()| fs::rename(&temp, path)) {
        let _ = fs::remove_file(&temp);
        return Err(write_error(path, source));
    }
    Ok(())
}

fn fill(mut file: File, contents: &str) -> io::Result<()> {
    file.write_all(contents.as_bytes())?;
    file.sync_all()
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

fn write_error(path: &Path, source: io::Error) -> ConfigError {
    ConfigError::Write {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(windows)]
fn protect_error(path: &Path, source: io::Error) -> ConfigError {
    ConfigError::Protect {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(unix)]
fn private(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(windows)]
fn private(options: &mut OpenOptions) {
    use std::os::windows::fs::OpenOptionsExt;
    options.access_mode(super::acl::ACCESS).share_mode(0);
}
