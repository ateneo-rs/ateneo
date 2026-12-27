// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashSet;
use std::sync::LazyLock;

use zeroize::Zeroizing;

const LIST: &str = include_str!("../../../data/common-passwords.txt");

static PASSWORDS: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| LIST.lines().filter(|line| !line.is_empty()).collect());

pub fn is_common(password: &str) -> bool {
    let lower = Zeroizing::new(password.to_lowercase());
    PASSWORDS.contains(lower.as_str())
}

pub fn count() -> usize {
    PASSWORDS.len()
}
