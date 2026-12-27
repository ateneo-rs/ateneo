// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use sqlx::types::Uuid;
use zeroize::Zeroizing;

use super::totp::TotpSeed;
use crate::auth::keys::EncryptionKey;

pub const NONCE_BYTES: usize = 12;

#[derive(Debug, thiserror::Error)]
pub enum SealError {
    #[error("the seed was encrypted with key {stored}, but the current key is {current}")]
    KeyMismatch { stored: i32, current: u32 },
    #[error("the key id does not fit in the database")]
    KeyId,
    #[error("the seed could not be decrypted")]
    Corrupt,
    #[error("random generator: {0}")]
    Random(#[from] getrandom::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedSeed {
    pub ciphertext: Vec<u8>,
    pub nonce: [u8; NONCE_BYTES],
    pub key_id: i32,
}

pub fn seal(key: &EncryptionKey, user_id: Uuid, seed: &TotpSeed) -> Result<SealedSeed, SealError> {
    let key_id = i32::try_from(key.id()).map_err(|_| SealError::KeyId)?;
    let mut nonce = [0u8; NONCE_BYTES];
    getrandom::fill(&mut nonce)?;
    let ciphertext = cipher(key)?
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: seed.as_bytes(),
                aad: user_id.as_bytes(),
            },
        )
        .map_err(|_| SealError::Corrupt)?;
    Ok(SealedSeed {
        ciphertext,
        nonce,
        key_id,
    })
}

pub fn open(
    key: &EncryptionKey,
    user_id: Uuid,
    sealed: &SealedSeed,
) -> Result<TotpSeed, SealError> {
    if i32::try_from(key.id()).ok() != Some(sealed.key_id) {
        return Err(SealError::KeyMismatch {
            stored: sealed.key_id,
            current: key.id(),
        });
    }
    let plain = Zeroizing::new(
        cipher(key)?
            .decrypt(
                (&sealed.nonce).into(),
                Payload {
                    msg: &sealed.ciphertext,
                    aad: user_id.as_bytes(),
                },
            )
            .map_err(|_| SealError::Corrupt)?,
    );
    TotpSeed::from_bytes(&plain).ok_or(SealError::Corrupt)
}

fn cipher(key: &EncryptionKey) -> Result<Aes256Gcm, SealError> {
    Aes256Gcm::new_from_slice(key.bytes()).map_err(|_| SealError::Corrupt)
}
