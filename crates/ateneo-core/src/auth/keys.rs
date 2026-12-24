// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;

use base64ct::{Base64, Encoding};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

pub const KEY_BYTES: usize = 32;
pub const LOGIN_EMAIL_LABEL: &[u8] = b"ateneo/login-email/v1";
pub const REDACTED: &str = "[REDACTED]";

pub struct EncryptionKey {
    id: u32,
    bytes: Zeroizing<[u8; KEY_BYTES]>,
}

impl EncryptionKey {
    pub fn new(id: u32, bytes: [u8; KEY_BYTES]) -> Self {
        Self {
            id,
            bytes: Zeroizing::new(bytes),
        }
    }

    pub fn generate(id: u32) -> Result<Self, getrandom::Error> {
        let mut bytes = Zeroizing::new([0u8; KEY_BYTES]);
        getrandom::fill(bytes.as_mut_slice())?;
        Ok(Self { id, bytes })
    }

    pub fn from_base64(id: u32, text: &str) -> Option<Self> {
        let mut bytes = Zeroizing::new([0u8; KEY_BYTES]);
        let decoded = Base64::decode(text.trim(), bytes.as_mut_slice()).ok()?;
        if decoded.len() != KEY_BYTES {
            return None;
        }
        Some(Self { id, bytes })
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn to_base64(&self) -> Zeroizing<String> {
        Zeroizing::new(Base64::encode_string(self.bytes.as_slice()))
    }

    pub fn login_email_key(&self) -> LoginEmailKey {
        LoginEmailKey(Zeroizing::new(hmac_sha256(
            self.bytes.as_slice(),
            LOGIN_EMAIL_LABEL,
        )))
    }

    pub(crate) fn bytes(&self) -> &[u8; KEY_BYTES] {
        &self.bytes
    }
}

impl fmt::Debug for EncryptionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { id, bytes: _ } = self;
        f.debug_struct("EncryptionKey")
            .field("id", id)
            .field("bytes", &format_args!("{REDACTED}"))
            .finish()
    }
}

#[derive(Clone)]
pub struct LoginEmailKey(Zeroizing<[u8; KEY_BYTES]>);

impl LoginEmailKey {
    pub fn email_hash(&self, email: &str) -> [u8; 32] {
        hmac_sha256(self.0.as_slice(), normalize_email(email).as_bytes())
    }
}

impl fmt::Debug for LoginEmailKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(_) = self;
        write!(f, "LoginEmailKey({REDACTED})")
    }
}

pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    #[expect(clippy::expect_used, reason = "HMAC accepts keys of any length")]
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&mac.finalize().into_bytes());
    out
}
