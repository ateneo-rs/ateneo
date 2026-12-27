// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt::{self, Write};

use zeroize::Zeroizing;

use crate::auth::keys::REDACTED;

pub const CODE_COUNT: u8 = 10;
pub const DIGIT_COUNT: usize = 8;
const SLOT_LETTERS: &str = "ABCDEFGHIJ";
const CODE_SPACE: u32 = 100_000_000;
const ACCEPT_BELOW: u32 = 4_200_000_000;

pub struct RecoveryCode {
    slot: u8,
    digits: Zeroizing<String>,
}

impl RecoveryCode {
    pub fn generate_set() -> Result<Vec<Self>, getrandom::Error> {
        (0..CODE_COUNT)
            .map(|slot| {
                Ok(Self {
                    slot,
                    digits: random_digits()?,
                })
            })
            .collect()
    }

    pub fn parse(input: &str) -> Option<Self> {
        let mut chars = input.trim().chars();
        let letter = chars.next()?.to_ascii_uppercase();
        let slot = u8::try_from(SLOT_LETTERS.find(letter)?).ok()?;
        let mut digits = Zeroizing::new(String::with_capacity(DIGIT_COUNT));
        for (index, ch) in chars.enumerate() {
            match index {
                0 | 5 if ch == '-' => {}
                1..=4 | 6..=9 if ch.is_ascii_digit() => digits.push(ch),
                _ => return None,
            }
        }
        (digits.len() == DIGIT_COUNT).then_some(Self { slot, digits })
    }

    pub fn slot(&self) -> u8 {
        self.slot
    }

    pub fn letter(&self) -> char {
        slot_letter(self.slot)
    }

    pub fn digits(&self) -> &str {
        &self.digits
    }

    pub fn to_text(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(String::with_capacity(DIGIT_COUNT + 3));
        text.push(self.letter());
        for (index, ch) in self.digits.chars().enumerate() {
            if index % 4 == 0 {
                text.push('-');
            }
            text.push(ch);
        }
        text
    }
}

impl fmt::Debug for RecoveryCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { slot, digits: _ } = self;
        f.debug_struct("RecoveryCode")
            .field("slot", &slot_letter(*slot))
            .field("digits", &format_args!("{REDACTED}"))
            .finish()
    }
}

pub fn slot_letter(slot: u8) -> char {
    char::from(b'A'.saturating_add(slot))
}

fn random_digits() -> Result<Zeroizing<String>, getrandom::Error> {
    loop {
        let mut bytes = Zeroizing::new([0u8; 4]);
        getrandom::fill(bytes.as_mut_slice())?;
        let value = u32::from_be_bytes(*bytes);
        if value < ACCEPT_BELOW {
            let mut digits = Zeroizing::new(String::with_capacity(DIGIT_COUNT));
            if write!(digits, "{:08}", value % CODE_SPACE).is_ok() {
                return Ok(digits);
            }
        }
    }
}
