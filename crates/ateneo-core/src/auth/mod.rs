// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

pub mod common;
pub mod context;
pub mod hashing;
pub mod keys;
pub mod login;
pub mod policy;
pub mod session;
pub mod throttle;
pub mod token;

use hashing::HashError;

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    #[error("password hashing: {0}")]
    Hash(#[from] HashError),
    #[error("random generator: {0}")]
    Random(#[from] getrandom::Error),
}
