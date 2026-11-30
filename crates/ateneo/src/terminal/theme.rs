// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-FileCopyrightText: 2023 Alexander Fadeev
// SPDX-License-Identifier: AGPL-3.0-or-later AND MIT

use cliclack::{StringCursor, Theme, ThemeState, termwrap};
use console::{Style, measure_text_width, style};

use crate::i18n::t;

#[derive(Debug, PartialEq, Eq)]
pub struct Symbols {
    pub step_active: &'static str,
    pub step_cancel: &'static str,
    pub step_error: &'static str,
    pub step_submit: &'static str,
    pub bar_start: &'static str,
    pub bar: &'static str,
    pub bar_end: &'static str,
    pub radio_active: &'static str,
    pub radio_inactive: &'static str,
    pub checkbox_active: &'static str,
    pub checkbox_selected: &'static str,
    pub checkbox_inactive: &'static str,
    pub password_mask: char,
    pub bar_h: &'static str,
    pub corner_top_right: &'static str,
    pub connect_left: &'static str,
    pub corner_bottom_right: &'static str,
    pub arrow_up: &'static str,
    pub arrow_down: &'static str,
    pub info: &'static str,
    pub warning: &'static str,
    pub error: &'static str,
    pub spinner: &'static str,
    pub progress: &'static str,
}

pub const UNICODE: Symbols = Symbols {
    step_active: "◆",
    step_cancel: "■",
    step_error: "▲",
    step_submit: "◇",
    bar_start: "┌",
    bar: "│",
    bar_end: "└",
    radio_active: "●",
    radio_inactive: "○",
    checkbox_active: "◻",
    checkbox_selected: "◼",
    checkbox_inactive: "◻",
    password_mask: '▪',
    bar_h: "─",
    corner_top_right: "╮",
    connect_left: "├",
    corner_bottom_right: "╯",
    arrow_up: "↑",
    arrow_down: "↓",
    info: "●",
    warning: "▲",
    error: "■",
    spinner: "◒◐◓◑",
    progress: "■□",
};

pub const ASCII: Symbols = Symbols {
    step_active: "*",
    step_cancel: "x",
    step_error: "x",
    step_submit: "o",
    bar_start: "+",
    bar: "|",
    bar_end: "+",
    radio_active: ">",
    radio_inactive: " ",
    checkbox_active: "[*]",
    checkbox_selected: "[+]",
    checkbox_inactive: "[ ]",
    password_mask: '*',
    bar_h: "-",
    corner_top_right: "+",
    connect_left: "+",
    corner_bottom_right: "+",
    arrow_up: "^",
    arrow_down: "v",
    info: "i",
    warning: "!",
    error: "x",
    spinner: "|/-\\",
    progress: "#-",
};

pub struct AteneoTheme {
    symbols: &'static Symbols,
}

impl AteneoTheme {
    pub fn new(symbols: &'static Symbols) -> Self {
        Self { symbols }
    }

    fn bar(&self, state: &ThemeState) -> String {
        self.bar_color(state).apply_to(self.symbols.bar).to_string()
    }

    fn framed(&self, state: &ThemeState, text: &str, line_style: &Style) -> String {
        text.lines().fold(String::new(), |acc, line| {
            format!(
                "{acc}{bar}  {line}\n",
                bar = self.bar(state),
                line = line_style.apply_to(line)
            )
        })
    }
}

impl Theme for AteneoTheme {
    fn state_symbol(&self, state: &ThemeState) -> String {
        let symbol = match state {
            ThemeState::Active => self.symbols.step_active,
            ThemeState::Cancel => self.symbols.step_cancel,
            ThemeState::Submit => self.symbols.step_submit,
            ThemeState::Error(_) => self.symbols.step_error,
        };
        self.state_symbol_color(state).apply_to(symbol).to_string()
    }

    fn radio_symbol(&self, state: &ThemeState, selected: bool) -> String {
        match state {
            ThemeState::Active if selected => style(self.symbols.radio_active).green().to_string(),
            ThemeState::Active => style(self.symbols.radio_inactive).dim().to_string(),
            _ => String::new(),
        }
    }

    fn checkbox_symbol(&self, state: &ThemeState, selected: bool, active: bool) -> String {
        match state {
            ThemeState::Active | ThemeState::Error(_) if selected => {
                style(self.symbols.checkbox_selected).green().to_string()
            }
            ThemeState::Active | ThemeState::Error(_) if active => {
                style(self.symbols.checkbox_active).cyan().to_string()
            }
            ThemeState::Active | ThemeState::Error(_) => {
                style(self.symbols.checkbox_inactive).dim().to_string()
            }
            _ => String::new(),
        }
    }

    fn remark_symbol(&self) -> String {
        self.bar_color(&ThemeState::Submit)
            .apply_to(self.symbols.connect_left)
            .to_string()
    }

    fn info_symbol(&self) -> String {
        style(self.symbols.info).blue().to_string()
    }

    fn warning_symbol(&self) -> String {
        style(self.symbols.warning).yellow().to_string()
    }

    fn error_symbol(&self) -> String {
        style(self.symbols.error).red().to_string()
    }

    fn active_symbol(&self) -> String {
        style(self.symbols.step_active).green().to_string()
    }

    fn submit_symbol(&self) -> String {
        style(self.symbols.step_submit).green().to_string()
    }

    fn password_mask(&self) -> char {
        self.symbols.password_mask
    }

    fn format_intro(&self, title: &str) -> String {
        let color = self.bar_color(&ThemeState::Submit);
        format!(
            "{start}  {title}\n{bar}\n",
            start = color.apply_to(self.symbols.bar_start),
            bar = color.apply_to(self.symbols.bar),
        )
    }

    fn format_outro(&self, message: &str) -> String {
        let color = self.bar_color(&ThemeState::Submit);
        format!(
            "{end}  {message}\n",
            end = color.apply_to(self.symbols.bar_end)
        )
    }

    fn format_outro_cancel(&self, message: &str) -> String {
        let color = self.bar_color(&ThemeState::Submit);
        format!(
            "{end}  {message}\n",
            end = color.apply_to(self.symbols.bar_end),
            message = style(message).red()
        )
    }

    fn format_header(&self, state: &ThemeState, prompt: &str) -> String {
        prompt
            .lines()
            .enumerate()
            .map(|(index, line)| {
                let symbol = if index == 0 {
                    self.state_symbol(state)
                } else {
                    self.bar(state)
                };
                format!("{symbol}  {line}\n")
            })
            .collect()
    }

    fn format_footer_with_message(&self, state: &ThemeState, message: &str) -> String {
        let end = self.symbols.bar_end;
        let text = match state {
            ThemeState::Active => format!("{end}  {message}"),
            ThemeState::Cancel => format!("{end}  {}", t("cancelled")),
            ThemeState::Submit => self.symbols.bar.to_string(),
            ThemeState::Error(err) => format!("{end}  {err}"),
        };
        format!("{}\n", self.bar_color(state).apply_to(text))
    }

    fn format_scroll_indicator(
        &self,
        state: &ThemeState,
        has_above: bool,
        has_below: bool,
    ) -> String {
        if !has_above && !has_below {
            return String::new();
        }
        let arrow = |symbol: &str, highlighted: bool| {
            if highlighted {
                style(symbol).cyan().to_string()
            } else {
                style(symbol).dim().to_string()
            }
        };
        format!(
            "{up}{slash}{down}",
            up = arrow(self.symbols.arrow_up, has_above),
            slash = self.bar_color(state).apply_to('/'),
            down = arrow(self.symbols.arrow_down, has_below),
        )
    }

    fn format_input(&self, state: &ThemeState, cursor: &StringCursor) -> String {
        let input_style = self.input_style(state);
        let mut input = match state {
            ThemeState::Active | ThemeState::Error(_) => {
                self.cursor_with_style(cursor, &input_style)
            }
            _ => cursor.to_string(),
        };
        if input.ends_with('\n') {
            input.push('\n');
        }
        self.framed(state, &input, &input_style)
    }

    fn format_placeholder(&self, state: &ThemeState, cursor: &StringCursor) -> String {
        let placeholder_style = self.placeholder_style(state);
        let placeholder = match state {
            ThemeState::Active | ThemeState::Error(_) => {
                self.cursor_with_style(cursor, &placeholder_style)
            }
            ThemeState::Cancel => String::new(),
            ThemeState::Submit => cursor.to_string(),
        };
        self.framed(state, &placeholder, &placeholder_style)
    }

    fn format_select_item(
        &self,
        state: &ThemeState,
        selected: bool,
        label: &str,
        hint: &str,
    ) -> String {
        match state {
            ThemeState::Cancel | ThemeState::Submit if !selected => String::new(),
            _ => format!(
                "{bar}  {item}\n",
                bar = self.bar(state),
                item = self.radio_item(state, selected, label, hint)
            ),
        }
    }

    fn format_multiselect_item(
        &self,
        state: &ThemeState,
        selected: bool,
        active: bool,
        label: &str,
        hint: &str,
    ) -> String {
        match state {
            ThemeState::Cancel | ThemeState::Submit if !selected => String::new(),
            _ => format!(
                "{bar}  {item}\n",
                bar = self.bar(state),
                item = self.checkbox_item(state, selected, active, label, hint),
            ),
        }
    }

    fn format_autocomplete_item(&self, _state: &ThemeState, active: bool, label: &str) -> String {
        format!(
            "{bar}  {item}\n",
            bar = self.bar(&ThemeState::Submit),
            item = self.simple_item(&ThemeState::Submit, active, label)
        )
    }

    fn format_confirm(&self, state: &ThemeState, confirm: bool) -> String {
        let yes = self.radio_item(state, confirm, &t("answer-yes"), "");
        let no = self.radio_item(state, !confirm, &t("answer-no"), "");
        let divider = match state {
            ThemeState::Active => self.placeholder_style(state).apply_to(" / ").to_string(),
            _ => String::new(),
        };
        format!("{bar}  {yes}{divider}{no}\n", bar = self.bar(state))
    }

    fn format_progress_message(&self, text: &str) -> String {
        let lines: Vec<&str> = text.lines().collect();
        let bar = self.bar(&ThemeState::Submit);
        let end = self
            .bar_color(&ThemeState::Submit)
            .apply_to(self.symbols.bar_end)
            .to_string();
        lines
            .iter()
            .enumerate()
            .map(|(index, line)| match index {
                0 => line.to_string(),
                _ if index < lines.len() - 1 => format!("{bar}  {line}"),
                _ => format!("{end}  {line}"),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn format_progress_with_state(
        &self,
        msg: &str,
        grouped: bool,
        last: bool,
        state: &ThemeState,
    ) -> String {
        let prefix = match state {
            _ if grouped => format!("{}  ", self.bar(state)),
            ThemeState::Active => String::new(),
            _ => format!("{}  ", self.state_symbol(state)),
        };
        let suffix = match state {
            _ if grouped && last => format!("\n{}", self.format_footer(state)),
            _ if grouped => String::new(),
            ThemeState::Active => String::new(),
            _ => format!("\n{}", self.bar(&ThemeState::Submit)),
        };
        if msg.is_empty() {
            suffix
        } else {
            format!("{prefix}{msg}{suffix}")
        }
    }

    fn spinner_chars(&self) -> String {
        self.symbols.spinner.to_string()
    }

    fn progress_chars(&self) -> String {
        self.symbols.progress.to_string()
    }

    fn format_note_with_symbol(
        &self,
        is_outro: bool,
        symbol: &str,
        prompt: &str,
        message: &str,
    ) -> String {
        let prompt = if measure_text_width(prompt) == 0 {
            ""
        } else {
            prompt
        };
        let prompt = termwrap(prompt, 7);
        let message = termwrap(message, 6);
        let color = self.bar_color(&ThemeState::Submit);
        let text_style = self.input_style(&ThemeState::Submit);
        let symbols = self.symbols;

        let symbol = if is_outro {
            color.apply_to(symbols.connect_left).to_string()
        } else {
            symbol.to_string()
        };
        let prompt_lines: Vec<&str> = prompt.lines().collect();
        let message = if prompt.is_empty() {
            format!("{message}\n")
        } else {
            format!("\n{message}\n")
        };
        let last_header = prompt_lines
            .last()
            .map(|line| format!("  {line} "))
            .unwrap_or_default();
        let width = message
            .split('\n')
            .map(|line| measure_text_width(line) + 2)
            .max()
            .unwrap_or(0)
            .max(measure_text_width(&last_header));

        let mut header: String = prompt_lines
            .iter()
            .take(prompt_lines.len().saturating_sub(1))
            .enumerate()
            .map(|(index, line)| {
                if index == 0 {
                    format!("{symbol}  {line}\n")
                } else {
                    format!("{bar}  {line}\n", bar = color.apply_to(symbols.bar))
                }
            })
            .collect();
        let left = if prompt_lines.len() > 1 {
            color.apply_to(symbols.bar).to_string()
        } else {
            symbol
        };
        header.push_str(&format!(
            "{left}{last_header}{line}{corner}\n",
            line = color.apply_to(
                symbols
                    .bar_h
                    .repeat(2 + width - measure_text_width(&last_header))
            ),
            corner = color.apply_to(symbols.corner_top_right),
        ));

        let body: String = message
            .lines()
            .map(|line| {
                format!(
                    "{bar}  {line}{spaces}{bar}\n",
                    bar = color.apply_to(symbols.bar),
                    line = text_style.apply_to(line),
                    spaces = " ".repeat(width - measure_text_width(line))
                )
            })
            .collect();

        let line = symbols.bar_h.repeat(width + 2);
        let footer = if is_outro {
            color
                .apply_to(format!(
                    "{}{line}{}\n",
                    symbols.bar_end, symbols.corner_bottom_right
                ))
                .to_string()
        } else {
            format!(
                "{}\n{}\n",
                color.apply_to(format!(
                    "{}{line}{}",
                    symbols.connect_left, symbols.corner_bottom_right
                )),
                color.apply_to(symbols.bar)
            )
        };

        header + &body + &footer
    }

    fn format_log_with_spacing(&self, text: &str, symbol: &str, spacing: bool) -> String {
        let extra = if spacing { "\n" } else { "" };
        let mut lines = text.lines().chain(extra.lines());
        let mut parts = Vec::new();
        if let Some(first) = lines.next() {
            parts.push(format!("{symbol}  {first}"));
        }
        for line in lines {
            parts.push(format!(
                "{bar}  {line}",
                bar = self.bar(&ThemeState::Submit)
            ));
        }
        parts.push(String::new());
        parts.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(symbols: &Symbols) -> String {
        [
            symbols.step_active,
            symbols.step_cancel,
            symbols.step_error,
            symbols.step_submit,
            symbols.bar_start,
            symbols.bar,
            symbols.bar_end,
            symbols.radio_active,
            symbols.radio_inactive,
            symbols.checkbox_active,
            symbols.checkbox_selected,
            symbols.checkbox_inactive,
            symbols.bar_h,
            symbols.corner_top_right,
            symbols.connect_left,
            symbols.corner_bottom_right,
            symbols.arrow_up,
            symbols.arrow_down,
            symbols.info,
            symbols.warning,
            symbols.error,
            symbols.spinner,
            symbols.progress,
        ]
        .concat()
            + &symbols.password_mask.to_string()
    }

    fn render(theme: &AteneoTheme) -> String {
        console::set_colors_enabled(false);
        let mut text = String::new();
        text += &theme.format_intro("Instalación");
        for state in [
            ThemeState::Active,
            ThemeState::Submit,
            ThemeState::Cancel,
            ThemeState::Error("mal".into()),
        ] {
            text += &theme.format_header(&state, "Pregunta");
            text += &theme.format_select_item(&state, true, "Uno", "detectado");
            text += &theme.format_select_item(&state, false, "Dos", "");
            text += &theme.format_confirm(&state, true);
            text += &theme.format_footer(&state);
            text += &theme.format_scroll_indicator(&state, true, true);
        }
        text += &theme.format_note("Resumen", "Dominio: a.edu");
        text += &theme.format_outro_note("Resumen", "Dominio: a.edu");
        text += &theme.format_log("hecho", &theme.active_symbol());
        text += &theme.format_log("aviso", &theme.warning_symbol());
        text += &theme.format_log("error", &theme.error_symbol());
        text += &theme.format_log("info", &theme.info_symbol());
        text += &theme.format_progress_message("uno\ndos\ntres");
        text += &theme.format_progress_with_state("msg", false, false, &ThemeState::Submit);
        text += &theme.format_outro("Listo");
        text += &theme.format_outro_cancel("Cancelado");
        text + &theme.spinner_chars() + &theme.progress_chars()
    }

    #[test]
    fn ascii_symbols_are_ascii() {
        assert!(all(&ASCII).is_ascii());
    }

    #[test]
    fn ascii_theme_draws_only_ascii_symbols() {
        let text = render(&AteneoTheme::new(&ASCII));

        let foreign: String = text
            .chars()
            .filter(|c| !c.is_ascii() && !"áéíóúñÍ".contains(*c))
            .collect();
        assert_eq!(foreign, "");
    }

    #[test]
    fn unicode_theme_draws_box_symbols() {
        let text = render(&AteneoTheme::new(&UNICODE));

        assert!(text.contains('┌'));
        assert!(text.contains('◇'));
        assert!(text.contains('╮'));
    }

    #[test]
    fn cancel_footer_is_in_spanish() {
        console::set_colors_enabled(false);
        let footer = AteneoTheme::new(&UNICODE).format_footer(&ThemeState::Cancel);

        assert!(footer.contains(&t("cancelled")));
        assert!(!footer.contains("Operation cancelled"));
    }
}
