// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashSet;
use std::sync::LazyLock;

const LIST: &str = include_str!("../../data/common-passwords.txt");

static PASSWORDS: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| LIST.lines().filter(|line| !line.is_empty()).collect());

pub fn is_common(password: &str) -> bool {
    PASSWORDS.contains(password.to_lowercase().as_str())
}

pub fn count() -> usize {
    PASSWORDS.len()
}
