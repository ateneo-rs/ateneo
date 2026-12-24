// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::BTreeSet;

use ateneo_core::auth::challenge::ChallengeToken;
use ateneo_core::auth::keys::EncryptionKey;
use ateneo_core::auth::recovery::{CODE_COUNT, RecoveryCode};
use ateneo_core::auth::seal::{self, SealError, SealedSeed};
use ateneo_core::auth::totp::TotpSeed;
use sqlx::types::Uuid;

fn key(id: u32) -> EncryptionKey {
    EncryptionKey::new(id, [9u8; 32])
}

fn user() -> Uuid {
    Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0001)
}

#[test]
fn seeds_round_trip_with_a_fresh_nonce() {
    let seed = TotpSeed::generate().unwrap();
    let first = seal::seal(&key(1), user(), &seed).unwrap();
    let second = seal::seal(&key(1), user(), &seed).unwrap();
    assert_ne!(first.nonce, second.nonce);
    assert_ne!(first.ciphertext, second.ciphertext);
    assert_eq!(first.key_id, 1);
    assert_eq!(first.ciphertext.len(), 20 + 16);
    assert_ne!(first.ciphertext.get(..20), Some(seed.as_bytes()));

    let opened = seal::open(&key(1), user(), &first).unwrap();
    assert_eq!(opened.as_bytes(), seed.as_bytes());
}

#[test]
fn a_changed_byte_fails() {
    let seed = TotpSeed::generate().unwrap();
    let sealed = seal::seal(&key(1), user(), &seed).unwrap();
    for index in 0..sealed.ciphertext.len() {
        let mut changed = sealed.clone();
        if let Some(byte) = changed.ciphertext.get_mut(index) {
            *byte ^= 0x01;
        }
        assert!(
            matches!(
                seal::open(&key(1), user(), &changed),
                Err(SealError::Corrupt)
            ),
            "{index}"
        );
    }
    let mut changed = sealed.clone();
    changed.nonce[0] ^= 0x01;
    assert!(matches!(
        seal::open(&key(1), user(), &changed),
        Err(SealError::Corrupt)
    ));
}

#[test]
fn a_seed_moved_to_another_account_fails() {
    let seed = TotpSeed::generate().unwrap();
    let sealed = seal::seal(&key(1), user(), &seed).unwrap();
    let other = Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0002);
    assert!(matches!(
        seal::open(&key(1), other, &sealed),
        Err(SealError::Corrupt)
    ));
}

#[test]
fn another_key_reports_the_mismatch() {
    let seed = TotpSeed::generate().unwrap();
    let sealed = seal::seal(&key(1), user(), &seed).unwrap();
    assert!(matches!(
        seal::open(&key(2), user(), &sealed),
        Err(SealError::KeyMismatch {
            stored: 1,
            current: 2
        })
    ));
    let relabeled = SealedSeed {
        key_id: 2,
        ..sealed.clone()
    };
    let second_key = EncryptionKey::new(2, [7u8; 32]);
    assert!(matches!(
        seal::open(&second_key, user(), &relabeled),
        Err(SealError::Corrupt)
    ));
    let other_bytes = EncryptionKey::new(1, [8u8; 32]);
    assert!(matches!(
        seal::open(&other_bytes, user(), &sealed),
        Err(SealError::Corrupt)
    ));
}

#[test]
fn recovery_codes_use_each_letter_once() {
    let codes = RecoveryCode::generate_set().unwrap();
    assert_eq!(codes.len(), usize::from(CODE_COUNT));
    let letters: BTreeSet<char> = codes.iter().map(RecoveryCode::letter).collect();
    assert_eq!(letters.into_iter().collect::<String>(), "ABCDEFGHIJ");
    for code in &codes {
        let text = code.to_text();
        assert_eq!(text.len(), 11, "{}", text.as_str());
        let mut chars = text.chars();
        assert_eq!(chars.next(), Some(code.letter()));
        for (index, ch) in chars.enumerate() {
            if index == 0 || index == 5 {
                assert_eq!(ch, '-', "{}", text.as_str());
            } else {
                assert!(ch.is_ascii_digit(), "{}", text.as_str());
            }
        }
        let parsed = RecoveryCode::parse(&text).unwrap();
        assert_eq!(parsed.slot(), code.slot());
        assert_eq!(parsed.digits(), code.digits());
    }
}

#[test]
fn recovery_codes_accept_lowercase_and_spaces_only() {
    let parsed = RecoveryCode::parse("  c-4821-9073 ").unwrap();
    assert_eq!(parsed.letter(), 'C');
    assert_eq!(parsed.slot(), 2);
    assert_eq!(parsed.digits(), "48219073");
    assert_eq!(parsed.to_text().as_str(), "C-4821-9073");

    for input in [
        "K-4821-9073",
        "C48219073",
        "C-48219073",
        "C-4821-907",
        "C-4821-90733",
        "C-4821-9O73",
        "C 4821 9073",
        "CC-4821-9073",
        "-4821-9073",
        "",
        "482190",
    ] {
        assert!(RecoveryCode::parse(input).is_none(), "{input}");
    }
}

#[test]
fn challenge_tokens_round_trip() {
    let token = ChallengeToken::generate().unwrap();
    let text = token.to_text();
    assert_eq!(text.len(), 43);
    let parsed = ChallengeToken::parse(&text).unwrap();
    assert_eq!(parsed.hash(), token.hash());
    assert!(ChallengeToken::parse("corto").is_none());
    assert_ne!(token.hash(), ChallengeToken::generate().unwrap().hash());
}
