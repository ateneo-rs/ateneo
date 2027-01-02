// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use sha2::{Digest, Sha256};

use super::hex::Hex;

pub(super) const TUPLE_SIZE: usize = 3;
pub(super) const TUPLES: usize = 3;

pub fn object_path(id: &str) -> String {
    let digest = Hex(&Sha256::digest(id)).to_string();
    let mut path = String::new();
    for (position, character) in (1..).zip(digest.chars().take(TUPLE_SIZE * TUPLES)) {
        path.push(character);
        if position % TUPLE_SIZE == 0 {
            path.push('/');
        }
    }
    path + &digest
}
