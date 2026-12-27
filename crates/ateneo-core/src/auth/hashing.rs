// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::sync::atomic::{AtomicUsize, Ordering};

use argon2::password_hash;
use argon2::{
    ARGON2ID_IDENT, Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier,
    Version,
};
use tokio::sync::{AcquireError, Semaphore};
use tokio::task::JoinError;
use zeroize::Zeroizing;

pub const MEMORY_KIB: u32 = 47_104;
pub const ITERATIONS: u32 = 1;
pub const PARALLELISM: u32 = 1;
pub const MAX_CONCURRENT_HASHES: usize = 4;

const DUMMY_SALT: &[u8] = b"ateneo-dummy-salt";

static PERMITS: Semaphore = Semaphore::const_new(MAX_CONCURRENT_HASHES);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static STARTED: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verification {
    Verified { needs_rehash: bool },
    Invalid,
}

#[derive(Debug, thiserror::Error)]
pub enum HashError {
    #[error("argon2: {0}")]
    Argon2(#[from] password_hash::Error),
    #[error("argon2 parameters: {0}")]
    Params(#[from] argon2::Error),
    #[error("hashing task failed: {0}")]
    Task(#[from] JoinError),
    #[error("hashing queue closed: {0}")]
    Queue(#[from] AcquireError),
}

struct Running;

impl Running {
    fn start() -> Self {
        STARTED.fetch_add(1, Ordering::SeqCst);
        let now = ACTIVE.fetch_add(1, Ordering::SeqCst) + 1;
        PEAK.fetch_max(now, Ordering::SeqCst);
        Self
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn active_hashes() -> usize {
    ACTIVE.load(Ordering::SeqCst)
}

pub fn peak_concurrent_hashes() -> usize {
    PEAK.load(Ordering::SeqCst)
}

pub fn started_hashes() -> usize {
    STARTED.load(Ordering::SeqCst)
}

pub async fn hash(password: &str) -> Result<String, HashError> {
    let permit = PERMITS.acquire().await?;
    let password = Zeroizing::new(password.to_owned());
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _running = Running::start();
        hash_now(&password)
    })
    .await?
}

pub async fn verify(password: &str, stored: Option<&str>) -> Result<Verification, HashError> {
    let permit = PERMITS.acquire().await?;
    let password = Zeroizing::new(password.to_owned());
    let stored = stored.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _running = Running::start();
        verify_now(&password, stored.as_deref())
    })
    .await?
}

fn hasher() -> Result<Argon2<'static>, HashError> {
    let params = Params::new(MEMORY_KIB, ITERATIONS, PARALLELISM, None)?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn hash_now(password: &str) -> Result<String, HashError> {
    Ok(hasher()?.hash_password(password.as_bytes())?.to_string())
}

fn verify_now(password: &str, stored: Option<&str>) -> Result<Verification, HashError> {
    let hasher = hasher()?;
    let Some(parsed) = stored.and_then(|text| PasswordHash::new(text).ok()) else {
        hasher.hash_password_with_salt(password.as_bytes(), DUMMY_SALT)?;
        return Ok(Verification::Invalid);
    };
    match hasher.verify_password(password.as_bytes(), &parsed) {
        Ok(()) => Ok(Verification::Verified {
            needs_rehash: needs_rehash(&parsed),
        }),
        Err(password_hash::Error::PasswordInvalid) => Ok(Verification::Invalid),
        Err(error) => Err(error.into()),
    }
}

fn needs_rehash(hash: &PasswordHash) -> bool {
    let current = Params::try_from(hash).is_ok_and(|params| {
        params.m_cost() == MEMORY_KIB
            && params.t_cost() == ITERATIONS
            && params.p_cost() == PARALLELISM
    });
    hash.algorithm != ARGON2ID_IDENT || hash.version != Some(Version::V0x13.into()) || !current
}
