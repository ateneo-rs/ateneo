// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

mod access;
pub mod admin;
mod credentials;
pub mod keys;
mod second_factor;
mod sign_in;

pub use access::{authz, mfa, permission, roles};
pub use credentials::{common, context, hashing, password, policy};
pub use second_factor::{recovery, seal, totp, two_factor};
pub use sign_in::{challenge, login, session, throttle, token};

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
