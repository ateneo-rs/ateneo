// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;
use std::io::{self, ErrorKind, Read};

use sha2::{Digest, Sha512};

use super::error::OcflError;
use super::hex::{self, Hex};

const BUFFER_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Checksum([u8; 64]);

impl Checksum {
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha512::digest(bytes).into())
    }

    pub(super) fn copy(
        mut from: impl Read,
        mut to: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<Self> {
        let mut digest = Sha512::new();
        let mut buffer = vec![0; BUFFER_BYTES];
        loop {
            let size = match from.read(&mut buffer) {
                Ok(0) => return Ok(Self(digest.finalize().into())),
                Ok(size) => size,
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            };
            let bytes = buffer.get(..size).ok_or(ErrorKind::InvalidData)?;
            digest.update(bytes);
            to(bytes)?;
        }
    }

    pub fn parse(text: &str) -> Result<Self, OcflError> {
        hex::decode(text)
            .map(Self)
            .ok_or(OcflError::InvalidChecksum)
    }
}

impl fmt::Display for Checksum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Hex(&self.0).fmt(f)
    }
}
