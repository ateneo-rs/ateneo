// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::HashSet;
use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Params, PasswordHasher, Version};
use ateneo_core::auth::common;
use ateneo_core::auth::context::{self, Context, Kind};
use ateneo_core::auth::hashing::{self, Verification};
use ateneo_core::auth::policy::{self, Problem};
use tokio::task::JoinSet;

const PREFIX: &str = "$argon2id$v=19$m=47104,t=1,p=1$";

fn data_file() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/data/common-passwords.txt");
    std::fs::read_to_string(path).expect("common password list")
}

fn context() -> Context<'static> {
    Context {
        domain: "repositorio.uce.edu.ec",
        institution_name: Some("Universidad Central del Ecuador"),
        institution_acronym: Some("UCE"),
        person_name: "María José Pérez",
        email: "mjperez@uce.edu.ec",
    }
}

fn bare_context() -> Context<'static> {
    Context {
        domain: "localhost",
        institution_name: None,
        institution_acronym: None,
        person_name: "Ana Li",
        email: "al@localhost",
    }
}

fn random_like(length: usize) -> String {
    "Zq7!mW2@kT9#vB4$".chars().cycle().take(length).collect()
}

#[test]
fn length_limits() {
    let context = bare_context();
    assert_eq!(
        policy::check(&random_like(14), &context),
        Err(Problem::TooShort)
    );
    for length in [15, 64, 256] {
        assert_eq!(policy::check(&random_like(length), &context), Ok(()));
    }
    assert_eq!(
        policy::check(&random_like(257), &context),
        Err(Problem::TooLong)
    );
}

#[test]
fn length_counts_characters_not_bytes() {
    let context = bare_context();
    assert_eq!(
        policy::check(&"ñ".repeat(14), &context),
        Err(Problem::TooShort)
    );
    assert_eq!(policy::check(&"ñ".repeat(15), &context), Ok(()));
    assert_eq!(
        policy::check(&"🔒".repeat(14), &context),
        Err(Problem::TooShort)
    );
    assert_eq!(policy::check(&"🔒".repeat(15), &context), Ok(()));
}

#[test]
fn passwords_are_not_normalized() {
    let context = bare_context();
    let composed = "\u{e9}".repeat(8);
    let decomposed = "e\u{301}".repeat(8);
    assert_eq!(policy::check(&composed, &context), Err(Problem::TooShort));
    assert_eq!(policy::check(&decomposed, &context), Ok(()));
    let padded = format!("  {}  ", random_like(15));
    assert_eq!(policy::check(&padded, &context), Ok(()));
}

#[test]
fn any_composition_is_accepted() {
    let context = bare_context();
    for password in [
        "nubes moradas sobre quito",
        "839201746592038",
        "NUBESMORADASSOBREQUITO",
        "!#$%&/()=?¡*[]{}",
    ] {
        assert_eq!(policy::check(password, &context), Ok(()), "{password}");
    }
}

#[test]
fn common_passwords_are_rejected_in_any_case() {
    let context = bare_context();
    let list = data_file();
    let sample: Vec<&str> = list.lines().step_by(1000).collect();
    assert!(!sample.is_empty());
    for password in sample {
        assert_eq!(
            policy::check(password, &context),
            Err(Problem::Common),
            "{password}"
        );
        assert_eq!(
            policy::check(&password.to_uppercase(), &context),
            Err(Problem::Common),
            "{password}"
        );
    }
}

#[test]
fn common_list_file_is_clean() {
    let list = data_file();
    let lines: Vec<&str> = list.lines().collect();
    assert_eq!(lines.len(), 10_898);
    assert_eq!(common::count(), 10_898);
    let unique: HashSet<&str> = lines.iter().copied().collect();
    assert_eq!(unique.len(), lines.len());
    for line in lines {
        assert!((15..=256).contains(&line.len()), "{line}");
        assert!(line.bytes().all(|b| (b' '..=b'~').contains(&b)), "{line}");
        assert_eq!(line, line.to_ascii_lowercase());
    }
}

#[test]
fn fixed_words_are_rejected() {
    let context = bare_context();
    for password in [
        "mi clave ATENEO segura 2026",
        "x Repositorio y mas texto",
        "soy InStItUcIoNaL de verdad",
    ] {
        assert_eq!(
            policy::check(password, &context),
            Err(Problem::ContainsContextWord(Kind::Ateneo)),
            "{password}"
        );
    }
}

#[test]
fn domain_parts_are_rejected() {
    let context = Context {
        domain: "biblioteca.ejemplo.org",
        ..bare_context()
    };
    assert_eq!(
        policy::check("visita EJEMPLO cada semana", &context),
        Err(Problem::ContainsContextWord(Kind::Domain))
    );
    assert_eq!(
        policy::check("la Biblioteca abre temprano", &context),
        Err(Problem::ContainsContextWord(Kind::Domain))
    );
    assert_eq!(policy::check("el puerto org no cuenta", &context), Ok(()));
}

#[test]
fn institution_name_and_acronym_are_rejected() {
    let context = context();
    assert_eq!(
        policy::check("la casa uce de colores", &context),
        Err(Problem::ContainsContextWord(Kind::Institution))
    );
    assert_eq!(
        policy::check("el sol del ecuador brilla", &context),
        Err(Problem::ContainsContextWord(Kind::Institution))
    );
}

#[test]
fn short_acronyms_do_not_count() {
    for acronym in ["U", "UG", "U.G."] {
        let context = Context {
            institution_acronym: Some(acronym),
            ..bare_context()
        };
        assert_eq!(
            policy::check("sugar sugar sugar dulce", &context),
            Ok(()),
            "{acronym}"
        );
    }
    let context = Context {
        institution_acronym: Some("E.P.N."),
        ..bare_context()
    };
    assert_eq!(
        policy::check("una serpiente epn verde", &context),
        Err(Problem::ContainsContextWord(Kind::Institution))
    );
}

#[test]
fn person_name_is_rejected_without_accents_or_case() {
    let context = context();
    for password in ["mi amiga MARÍA viaja lejos", "mi amiga maria viaja lejos"] {
        assert_eq!(
            policy::check(password, &context),
            Err(Problem::ContainsContextWord(Kind::Name)),
            "{password}"
        );
    }
    assert_eq!(
        policy::check("jose camina por el parque", &context),
        Err(Problem::ContainsContextWord(Kind::Name))
    );
}

#[test]
fn email_local_part_is_rejected() {
    let context = Context {
        email: "lector.azul99@localhost",
        ..bare_context()
    };
    assert_eq!(
        policy::check("mi LECTOR favorito es otro", &context),
        Err(Problem::ContainsContextWord(Kind::Email))
    );
    assert_eq!(
        policy::check("un cielo azul99 sin nubes", &context),
        Err(Problem::ContainsContextWord(Kind::Email))
    );
}

#[test]
fn words_under_four_letters_do_not_count() {
    let context = bare_context();
    assert_eq!(policy::check("banana liana tropical", &context), Ok(()));
}

#[test]
fn folding_never_needs_more_than_twice_the_bytes() {
    for c in char::MIN..=char::MAX {
        let text = c.to_string();
        assert!(context::fold(&text).len() <= 2 * text.len(), "{c:?}");
    }
}

#[tokio::test]
async fn hash_uses_argon2id_with_the_approved_parameters() {
    let hash = hashing::hash("nubes moradas sobre quito").await.unwrap();
    assert!(hash.starts_with(PREFIX), "{hash}");
    let parts: Vec<&str> = hash.split('$').collect();
    assert_eq!(parts.len(), 6, "{hash}");
    assert_eq!(parts[4].len(), 22, "{hash}");
    assert_eq!(parts[5].len(), 43, "{hash}");
}

#[tokio::test]
async fn each_hash_has_its_own_salt() {
    let first = hashing::hash("nubes moradas sobre quito").await.unwrap();
    let second = hashing::hash("nubes moradas sobre quito").await.unwrap();
    assert_ne!(first, second);
}

#[tokio::test]
async fn verify_accepts_the_right_password_only() {
    let hash = hashing::hash("nubes moradas sobre quito").await.unwrap();
    assert_eq!(
        hashing::verify("nubes moradas sobre quito", Some(&hash))
            .await
            .unwrap(),
        Verification::Verified {
            needs_rehash: false
        }
    );
    assert_eq!(
        hashing::verify("Nubes moradas sobre quito", Some(&hash))
            .await
            .unwrap(),
        Verification::Invalid
    );
}

#[tokio::test]
async fn verify_does_not_normalize() {
    let composed = "caf\u{e9} con leche y pan";
    let decomposed = "cafe\u{301} con leche y pan";
    let hash = hashing::hash(composed).await.unwrap();
    assert_eq!(
        hashing::verify(decomposed, Some(&hash)).await.unwrap(),
        Verification::Invalid
    );
}

#[tokio::test]
async fn old_parameters_need_rehash() {
    let params = Params::new(19_456, 2, 1, None).unwrap();
    let old = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(b"nubes moradas sobre quito")
        .unwrap()
        .to_string();
    assert_eq!(
        hashing::verify("nubes moradas sobre quito", Some(&old))
            .await
            .unwrap(),
        Verification::Verified { needs_rehash: true }
    );
}

#[tokio::test]
async fn missing_or_malformed_hash_is_invalid() {
    for stored in [None, Some(""), Some("not a hash"), Some("$argon2id$v=19$")] {
        assert_eq!(
            hashing::verify("nubes moradas sobre quito", stored)
                .await
                .unwrap(),
            Verification::Invalid,
            "{stored:?}"
        );
    }
}

#[tokio::test]
async fn concurrent_hashes_finish() {
    let mut tasks = JoinSet::new();
    for index in 0..8 {
        tasks.spawn(async move { hashing::hash(&format!("contraseña concurrente {index}")).await });
    }
    let mut hashes = HashSet::new();
    while let Some(result) = tasks.join_next().await {
        let hash = result.unwrap().unwrap();
        assert!(hash.starts_with(PREFIX));
        hashes.insert(hash);
    }
    assert_eq!(hashes.len(), 8);
}

async fn wait_until(condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[tokio::test]
async fn cancelled_hashes_keep_their_turn_until_they_finish() {
    let mut cancelled = JoinSet::new();
    for index in 0..12 {
        cancelled
            .spawn(async move { hashing::hash(&format!("contraseña cancelada {index}")).await });
    }
    wait_until(|| hashing::active_hashes() > 0).await;
    cancelled.abort_all();
    while cancelled.join_next().await.is_some() {}

    let mut tasks = JoinSet::new();
    for index in 0..8 {
        tasks.spawn(async move { hashing::hash(&format!("contraseña posterior {index}")).await });
    }
    while let Some(result) = tasks.join_next().await {
        assert!(result.unwrap().unwrap().starts_with(PREFIX));
    }
    wait_until(|| hashing::active_hashes() == 0).await;

    let peak = hashing::peak_concurrent_hashes();
    assert!(peak >= 1, "{peak}");
    assert!(peak <= hashing::MAX_CONCURRENT_HASHES, "{peak}");
}
