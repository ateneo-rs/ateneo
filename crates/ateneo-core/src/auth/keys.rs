// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

pub const KEY_BYTES: usize = 32;
pub const LOGIN_EMAIL_LABEL: &[u8] = b"ateneo/login-email/v1";

pub struct EncryptionKey {
    id: u32,
    bytes: [u8; KEY_BYTES],
}

impl EncryptionKey {
    pub fn new(id: u32, bytes: [u8; KEY_BYTES]) -> Self {
        Self { id, bytes }
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn login_email_key(&self) -> LoginEmailKey {
        LoginEmailKey(hmac_sha256(&self.bytes, LOGIN_EMAIL_LABEL))
    }
}

impl fmt::Debug for EncryptionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptionKey")
            .field("id", &self.id)
            .field("bytes", &"***")
            .finish()
    }
}

#[derive(Clone)]
pub struct LoginEmailKey([u8; KEY_BYTES]);

impl LoginEmailKey {
    pub fn email_hash(&self, email: &str) -> [u8; 32] {
        hmac_sha256(&self.0, normalize_email(email).as_bytes())
    }
}

impl fmt::Debug for LoginEmailKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LoginEmailKey(***)")
    }
}

pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&mac.finalize().into_bytes());
    out
}
