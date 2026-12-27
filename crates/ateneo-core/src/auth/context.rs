// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use zeroize::Zeroizing;

const FIXED_WORDS: [&str; 3] = ["ateneo", "repositorio", "institucional"];
const SEPARATORS: [char; 5] = [' ', '.', '-', '_', '+'];
const MIN_WORD_LENGTH: usize = 4;
const MIN_ACRONYM_LENGTH: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ateneo,
    Domain,
    Institution,
    Name,
    Email,
}

#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    pub domain: &'a str,
    pub institution_name: Option<&'a str>,
    pub institution_acronym: Option<&'a str>,
    pub person_name: &'a str,
    pub email: &'a str,
}

impl Context<'_> {
    pub fn find_in(&self, password: &str) -> Option<Kind> {
        let folded = Zeroizing::new(fold(password));
        self.words()
            .into_iter()
            .find(|(_, word)| folded.contains(word.as_str()))
            .map(|(kind, _)| kind)
    }

    fn words(&self) -> Vec<(Kind, String)> {
        let mut words = Vec::new();
        for word in FIXED_WORDS {
            push(&mut words, Kind::Ateneo, word, MIN_WORD_LENGTH);
        }
        push_whole_and_parts(&mut words, Kind::Domain, self.domain);
        if let Some(name) = self.institution_name {
            push_parts(&mut words, Kind::Institution, name);
        }
        if let Some(acronym) = self.institution_acronym {
            let joined: String = acronym
                .chars()
                .filter(|c| !SEPARATORS.contains(c))
                .collect();
            push(&mut words, Kind::Institution, &joined, MIN_ACRONYM_LENGTH);
        }
        push_parts(&mut words, Kind::Name, self.person_name);
        let local = self.email.split('@').next().unwrap_or_default();
        push_whole_and_parts(&mut words, Kind::Email, local);
        words
    }
}

fn push_whole_and_parts(words: &mut Vec<(Kind, String)>, kind: Kind, text: &str) {
    push(words, kind, text.trim(), MIN_WORD_LENGTH);
    push_parts(words, kind, text);
}

fn push_parts(words: &mut Vec<(Kind, String)>, kind: Kind, text: &str) {
    for part in text.split(SEPARATORS) {
        push(words, kind, part, MIN_WORD_LENGTH);
    }
}

fn push(words: &mut Vec<(Kind, String)>, kind: Kind, word: &str, min_length: usize) {
    let folded = fold(word);
    if folded.chars().count() >= min_length {
        words.push((kind, folded));
    }
}

pub fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len().saturating_mul(2));
    folded.extend(text.chars().flat_map(char::to_lowercase).map(|c| match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        other => other,
    }));
    folded
}
