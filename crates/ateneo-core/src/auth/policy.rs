// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::common;
use super::context::{Context, Kind};

pub const MIN_LENGTH: usize = 15;
pub const MAX_LENGTH: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    TooShort,
    TooLong,
    Common,
    ContainsContextWord(Kind),
}

pub fn check(password: &str, context: &Context<'_>) -> Result<(), Problem> {
    let length = password.chars().count();
    if length < MIN_LENGTH {
        return Err(Problem::TooShort);
    }
    if length > MAX_LENGTH {
        return Err(Problem::TooLong);
    }
    if common::is_common(password) {
        return Err(Problem::Common);
    }
    if let Some(kind) = context.find_in(password) {
        return Err(Problem::ContainsContextWord(kind));
    }
    Ok(())
}
