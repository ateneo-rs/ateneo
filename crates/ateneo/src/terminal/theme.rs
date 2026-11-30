// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use cliclack::{Theme, ThemeState};
use console::Emoji;

use crate::i18n::t;

const BAR: Emoji = Emoji("│", "|");

pub struct AteneoTheme;

impl Theme for AteneoTheme {
    fn format_confirm(&self, state: &ThemeState, confirm: bool) -> String {
        let yes = self.radio_item(state, confirm, &t("answer-yes"), "");
        let no = self.radio_item(state, !confirm, &t("answer-no"), "");
        let divider = match state {
            ThemeState::Active => self.placeholder_style(state).apply_to(" / ").to_string(),
            _ => String::new(),
        };
        format!(
            "{bar}  {yes}{divider}{no}\n",
            bar = self.bar_color(state).apply_to(BAR),
        )
    }
}
