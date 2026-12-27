// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

pub mod admin;
pub mod authz;
pub mod challenge;
pub mod common;
pub mod context;
pub mod hashing;
pub mod keys;
pub mod login;
pub mod mfa;
pub mod password;
pub mod permission;
pub mod policy;
pub mod recovery;
pub mod roles;
pub mod seal;
pub mod session;
pub mod throttle;
pub mod token;
pub mod totp;
pub mod two_factor;

use hashing::HashError;
use seal::SealError;
use totp::TotpError;

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    #[error("password hashing: {0}")]
    Hash(#[from] HashError),
    #[error("random generator: {0}")]
    Random(#[from] getrandom::Error),
    #[error("date out of range")]
    Clock,
    #[error("two-step seed: {0}")]
    Seal(#[from] SealError),
    #[error("two-step code: {0}")]
    Totp(#[from] TotpError),
}
