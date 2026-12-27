// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;
use std::marker::PhantomData;

use base64ct::{Base64UrlUnpadded, Encoding};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::auth::keys::REDACTED;

pub const TOKEN_BYTES: usize = 32;
pub const TOKEN_TEXT_LEN: usize = 43;

pub trait TokenKind {
    const NAME: &'static str;
}

pub enum SessionKind {}

impl TokenKind for SessionKind {
    const NAME: &'static str = "Token";
}

pub type Token = SecretToken<SessionKind>;

pub struct SecretToken<K>(Zeroizing<[u8; TOKEN_BYTES]>, PhantomData<K>);

impl<K> SecretToken<K> {
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = Zeroizing::new([0u8; TOKEN_BYTES]);
        getrandom::fill(bytes.as_mut_slice())?;
        Ok(Self(bytes, PhantomData))
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != TOKEN_TEXT_LEN {
            return None;
        }
        let mut bytes = Zeroizing::new([0u8; TOKEN_BYTES]);
        let decoded = Base64UrlUnpadded::decode(text, bytes.as_mut_slice()).ok()?;
        if decoded.len() != TOKEN_BYTES {
            return None;
        }
        Some(Self(bytes, PhantomData))
    }

    pub fn to_text(&self) -> Zeroizing<String> {
        Zeroizing::new(Base64UrlUnpadded::encode_string(self.0.as_slice()))
    }

    pub fn hash(&self) -> [u8; 32] {
        Sha256::digest(self.0.as_slice()).into()
    }
}

impl<K: TokenKind> fmt::Debug for SecretToken<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(_, _) = self;
        write!(f, "{}({REDACTED})", K::NAME)
    }
}
