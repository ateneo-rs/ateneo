// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;
use std::fmt::Write as _;

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::auth::keys::REDACTED;

pub const SEED_BYTES: usize = 20;
pub const STEP_SECONDS: u64 = 30;
pub const DIGITS: u32 = 6;
const MAX_DIGITS: u32 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Sha1,
    Sha256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TotpError {
    #[error("unsupported number of digits: {0}")]
    Digits(u32),
    #[error("invalid HMAC key")]
    Key,
    #[error("time outside the supported range")]
    Time,
}

pub struct TotpSeed(Zeroizing<[u8; SEED_BYTES]>);

impl TotpSeed {
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = Zeroizing::new([0u8; SEED_BYTES]);
        getrandom::fill(bytes.as_mut_slice())?;
        Ok(Self(bytes))
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != SEED_BYTES {
            return None;
        }
        let mut seed = Zeroizing::new([0u8; SEED_BYTES]);
        seed.as_mut_slice().copy_from_slice(bytes);
        Some(Self(seed))
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }

    pub fn to_base32(&self) -> Zeroizing<String> {
        Zeroizing::new(base32(self.as_bytes()))
    }

    pub fn otpauth_uri(&self, issuer: &str, account: &str) -> Zeroizing<String> {
        let secret = self.to_base32();
        let issuer = percent_encode(issuer);
        let account = percent_encode(account);
        Zeroizing::new(format!(
            "otpauth://totp/{issuer}:{account}?secret={}&issuer={issuer}&algorithm=SHA1&digits={DIGITS}&period={STEP_SECONDS}",
            secret.as_str()
        ))
    }
}

impl fmt::Debug for TotpSeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(_) = self;
        write!(f, "TotpSeed({REDACTED})")
    }
}

pub fn hotp_truncated(algorithm: Algorithm, key: &[u8], counter: u64) -> Result<u32, TotpError> {
    let message = counter.to_be_bytes();
    let mac = match algorithm {
        Algorithm::Sha1 => mac::<Hmac<Sha1>>(key, &message)?,
        Algorithm::Sha256 => mac::<Hmac<Sha256>>(key, &message)?,
    };
    dynamic_truncation(&mac).ok_or(TotpError::Key)
}

pub fn hotp(algorithm: Algorithm, key: &[u8], counter: u64, digits: u32) -> Result<u32, TotpError> {
    let modulus = modulus(digits)?;
    Ok(hotp_truncated(algorithm, key, counter)? % modulus)
}

pub fn time_step(unix_seconds: i64, step_seconds: u64) -> Result<u64, TotpError> {
    u64::try_from(unix_seconds)
        .map_err(|_| TotpError::Time)?
        .checked_div(step_seconds)
        .ok_or(TotpError::Time)
}

pub fn totp(
    algorithm: Algorithm,
    key: &[u8],
    unix_seconds: i64,
    step_seconds: u64,
    digits: u32,
) -> Result<u32, TotpError> {
    hotp(
        algorithm,
        key,
        time_step(unix_seconds, step_seconds)?,
        digits,
    )
}

pub fn format_code(code: u32, digits: u32) -> Result<String, TotpError> {
    modulus(digits)?;
    let width = usize::try_from(digits).map_err(|_| TotpError::Digits(digits))?;
    Ok(format!("{code:0width$}"))
}

pub fn looks_like_code(input: &str) -> bool {
    let input = input.trim();
    usize::try_from(DIGITS).is_ok_and(|digits| input.len() == digits)
        && input.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn verify(
    seed: &TotpSeed,
    input: &str,
    unix_seconds: i64,
    last_used_step: Option<u64>,
) -> Result<Option<u64>, TotpError> {
    if !looks_like_code(input) {
        return Ok(None);
    }
    let input = input.trim();
    let current = time_step(unix_seconds, STEP_SECONDS)?;
    let candidates = [
        current.checked_sub(1),
        Some(current),
        current.checked_add(1),
    ];
    let mut accepted = None;
    for step in candidates.into_iter().flatten() {
        let code = format_code(
            hotp(Algorithm::Sha1, seed.as_bytes(), step, DIGITS)?,
            DIGITS,
        )?;
        let equal = bool::from(code.as_bytes().ct_eq(input.as_bytes()));
        let fresh = last_used_step.is_none_or(|last| step > last);
        if equal && fresh {
            accepted = Some(step);
        }
    }
    Ok(accepted)
}

pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(5) {
        let mut block = [0u8; 5];
        for (slot, byte) in block.iter_mut().zip(chunk) {
            *slot = *byte;
        }
        let value = block
            .iter()
            .fold(0u64, |value, byte| (value << 8) | u64::from(*byte));
        let emitted = match chunk.len() {
            1 => 2,
            2 => 4,
            3 => 5,
            4 => 7,
            _ => 8,
        };
        for index in 0..8u32 {
            if index < emitted {
                let [.., low] = ((value >> (35 - 5 * index)) & 0x1f).to_be_bytes();
                out.push(base32_symbol(low));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn base32_symbol(value: u8) -> char {
    match value {
        0..=25 => char::from(b'A' + value),
        _ => char::from(b'2' + (value - 26)),
    }
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn modulus(digits: u32) -> Result<u32, TotpError> {
    if !(1..=MAX_DIGITS).contains(&digits) {
        return Err(TotpError::Digits(digits));
    }
    10u32.checked_pow(digits).ok_or(TotpError::Digits(digits))
}

fn mac<M: Mac + KeyInit>(key: &[u8], message: &[u8]) -> Result<Vec<u8>, TotpError> {
    let mut mac = <M as KeyInit>::new_from_slice(key).map_err(|_| TotpError::Key)?;
    mac.update(message);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn dynamic_truncation(mac: &[u8]) -> Option<u32> {
    let offset = usize::from(mac.last()? & 0x0f);
    let end = offset.checked_add(4)?;
    let chunk = mac.get(offset..end)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*chunk) & 0x7fff_ffff)
}
