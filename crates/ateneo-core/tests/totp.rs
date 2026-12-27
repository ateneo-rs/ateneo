// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use ateneo_core::auth::challenge::ChallengeToken;
use ateneo_core::auth::password::Password;
use ateneo_core::auth::recovery::RecoveryCode;
use ateneo_core::auth::totp::{
    self, Algorithm, DIGITS, SEED_BYTES, STEP_SECONDS, TotpError, TotpSeed,
};

const RFC_SEED_SHA1: &[u8] = b"12345678901234567890";
const RFC_SEED_SHA256: &[u8] = b"12345678901234567890123456789012";
const NOW: i64 = 1_893_456_000;

fn code_at(seed: &TotpSeed, unix: i64) -> String {
    let code = totp::totp(Algorithm::Sha1, seed.as_bytes(), unix, STEP_SECONDS, DIGITS).unwrap();
    totp::format_code(code, DIGITS).unwrap()
}

#[test]
fn hotp_matches_rfc_4226_appendix_d() {
    let vectors: [(u64, u32, &str); 10] = [
        (0, 0x4c93_cf18, "755224"),
        (1, 0x4139_7eea, "287082"),
        (2, 0x082f_ef30, "359152"),
        (3, 0x66ef_7655, "969429"),
        (4, 0x61c5_938a, "338314"),
        (5, 0x33c0_83d4, "254676"),
        (6, 0x7256_c032, "287922"),
        (7, 0x04e5_b397, "162583"),
        (8, 0x2823_443f, "399871"),
        (9, 0x2679_dc69, "520489"),
    ];
    for (counter, truncated, expected) in vectors {
        assert_eq!(
            totp::hotp_truncated(Algorithm::Sha1, RFC_SEED_SHA1, counter).unwrap(),
            truncated,
            "{counter}"
        );
        let code = totp::hotp(Algorithm::Sha1, RFC_SEED_SHA1, counter, 6).unwrap();
        assert_eq!(totp::format_code(code, 6).unwrap(), expected, "{counter}");
    }
}

#[test]
fn totp_matches_rfc_6238_appendix_b_with_sha1() {
    let vectors: [(i64, u64, &str); 6] = [
        (59, 0x0000_0000_0000_0001, "94287082"),
        (1_111_111_109, 0x0000_0000_0235_23EC, "07081804"),
        (1_111_111_111, 0x0000_0000_0235_23ED, "14050471"),
        (1_234_567_890, 0x0000_0000_0273_EF07, "89005924"),
        (2_000_000_000, 0x0000_0000_03F9_40AA, "69279037"),
        (20_000_000_000, 0x0000_0000_27BC_86AA, "65353130"),
    ];
    for (time, step, expected) in vectors {
        assert_eq!(totp::time_step(time, 30).unwrap(), step, "{time}");
        let code = totp::totp(Algorithm::Sha1, RFC_SEED_SHA1, time, 30, 8).unwrap();
        assert_eq!(totp::format_code(code, 8).unwrap(), expected, "{time}");
    }
}

#[test]
fn totp_matches_rfc_6238_appendix_b_with_sha256() {
    let vectors: [(i64, &str); 6] = [
        (59, "46119246"),
        (1_111_111_109, "68084774"),
        (1_111_111_111, "67062674"),
        (1_234_567_890, "91819424"),
        (2_000_000_000, "90698825"),
        (20_000_000_000, "77737706"),
    ];
    for (time, expected) in vectors {
        let code = totp::totp(Algorithm::Sha256, RFC_SEED_SHA256, time, 30, 8).unwrap();
        assert_eq!(totp::format_code(code, 8).unwrap(), expected, "{time}");
    }
}

#[test]
fn six_digits_are_the_last_six_of_eight() {
    for counter in 0..50 {
        let eight = totp::hotp(Algorithm::Sha1, RFC_SEED_SHA1, counter, 8).unwrap();
        let six = totp::hotp(Algorithm::Sha1, RFC_SEED_SHA1, counter, 6).unwrap();
        assert_eq!(eight % 1_000_000, six, "{counter}");
    }
}

#[test]
fn digits_and_times_outside_the_range_are_errors() {
    assert_eq!(
        totp::hotp(Algorithm::Sha1, RFC_SEED_SHA1, 0, 0),
        Err(TotpError::Digits(0))
    );
    assert_eq!(
        totp::hotp(Algorithm::Sha1, RFC_SEED_SHA1, 0, 10),
        Err(TotpError::Digits(10))
    );
    assert_eq!(totp::time_step(-1, 30), Err(TotpError::Time));
    assert_eq!(totp::time_step(59, 0), Err(TotpError::Time));
}

#[test]
fn base32_matches_rfc_4648() {
    let vectors = [
        ("", ""),
        ("f", "MY======"),
        ("fo", "MZXQ===="),
        ("foo", "MZXW6==="),
        ("foob", "MZXW6YQ="),
        ("fooba", "MZXW6YTB"),
        ("foobar", "MZXW6YTBOI======"),
    ];
    for (input, expected) in vectors {
        assert_eq!(totp::base32(input.as_bytes()), expected, "{input}");
    }
}

#[test]
fn a_code_works_one_step_around_and_only_once() {
    let seed = TotpSeed::generate().unwrap();
    let step = totp::time_step(NOW, STEP_SECONDS).unwrap();
    let step_seconds = i64::try_from(STEP_SECONDS).unwrap();

    let current = code_at(&seed, NOW);
    assert_eq!(
        totp::verify(&seed, &current, NOW, None).unwrap(),
        Some(step)
    );
    assert_eq!(
        totp::verify(&seed, &format!(" {current} "), NOW, None).unwrap(),
        Some(step)
    );
    assert_eq!(
        totp::verify(&seed, &current, NOW, Some(step)).unwrap(),
        None
    );

    let previous = code_at(&seed, NOW - step_seconds);
    assert_eq!(
        totp::verify(&seed, &previous, NOW, None).unwrap(),
        Some(step - 1)
    );
    assert_eq!(
        totp::verify(&seed, &previous, NOW, Some(step - 1)).unwrap(),
        None
    );
    let next = code_at(&seed, NOW + step_seconds);
    assert_eq!(
        totp::verify(&seed, &next, NOW, Some(step)).unwrap(),
        Some(step + 1)
    );

    let two_back = code_at(&seed, NOW - 2 * step_seconds);
    let two_ahead = code_at(&seed, NOW + 2 * step_seconds);
    for far in [two_back, two_ahead] {
        if far != current && far != previous && far != code_at(&seed, NOW + step_seconds) {
            assert_eq!(totp::verify(&seed, &far, NOW, None).unwrap(), None);
        }
    }
}

#[test]
fn only_six_ascii_digits_look_like_a_code() {
    assert!(totp::looks_like_code("123456"));
    assert!(totp::looks_like_code(" 123456 "));
    for input in ["12345", "1234567", "12345a", "١٢٣٤٥٦", "C-1234-5678", ""] {
        assert!(!totp::looks_like_code(input), "{input}");
    }
}

#[test]
fn seeds_have_160_bits_and_a_standard_link() {
    let seed = TotpSeed::generate().unwrap();
    assert_eq!(seed.as_bytes().len(), SEED_BYTES);
    assert_eq!(SEED_BYTES * 8, 160);
    assert_ne!(seed.as_bytes(), TotpSeed::generate().unwrap().as_bytes());

    let secret = seed.to_base32();
    assert_eq!(secret.len(), 32);
    assert!(!secret.contains('='));

    let link = seed.otpauth_uri("Repositorio UCE", "ana@uce.edu.ec");
    assert_eq!(
        link.as_str(),
        format!(
            "otpauth://totp/Repositorio%20UCE:ana%40uce.edu.ec?secret={}&issuer=Repositorio%20UCE&algorithm=SHA1&digits=6&period=30",
            secret.as_str()
        )
    );
    assert!(TotpSeed::from_bytes(&[1u8; 19]).is_none());
    assert!(TotpSeed::from_bytes(&[1u8; 20]).is_some());
}

#[test]
fn secret_types_hide_their_contents_in_debug() {
    let seed = TotpSeed::from_bytes(&[0x41u8; 20]).unwrap();
    assert_eq!(format!("{seed:?}"), "TotpSeed([REDACTED])");
    assert_eq!(format!("{seed:#?}"), "TotpSeed([REDACTED])");

    let code = RecoveryCode::parse("C-4821-9073").unwrap();
    assert_eq!(
        format!("{code:?}"),
        "RecoveryCode { slot: 'C', digits: [REDACTED] }"
    );
    assert!(!format!("{code:#?}").contains("4821"));

    let token = ChallengeToken::generate().unwrap();
    let shown = format!("{token:?}");
    assert_eq!(shown, "ChallengeToken([REDACTED])");
    assert!(!shown.contains(token.to_text().as_str()));

    let password = Password::new("nubes moradas sobre quito");
    assert_eq!(password.expose(), "nubes moradas sobre quito");
    assert_eq!(format!("{password:?}"), "Password([REDACTED])");
    assert_eq!(format!("{password:#?}"), "Password([REDACTED])");
}
