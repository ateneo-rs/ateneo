// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::io::{self, BufRead};

use ateneo_core::auth::password::Password;
use ateneo_core::auth::policy;
use console::{Key, Term};
use zeroize::{Zeroize, Zeroizing};

use crate::exit::{Exit, Prompt};
use crate::i18n::{t, tr};
use crate::terminal::{self, Mode};

const PASSWORD_CAPACITY: usize = policy::MAX_LENGTH * 4;

pub struct Choice<T> {
    pub value: T,
    pub label: String,
    pub hint: String,
}

fn plain() -> bool {
    terminal::mode() == Mode::Plain
}

fn animated() -> bool {
    matches!(terminal::mode(), Mode::Full | Mode::Ascii)
}

pub fn choose<T: Clone + Eq>(prompt: &str, choices: Vec<Choice<T>>) -> Result<Option<T>, Exit> {
    choose_or(prompt, choices, &t("choice-other"))
}

pub fn choose_or<T: Clone + Eq>(
    prompt: &str,
    choices: Vec<Choice<T>>,
    other: &str,
) -> Result<Option<T>, Exit> {
    if choices.is_empty() {
        return Ok(None);
    }
    let mut items: Vec<Choice<Option<T>>> = choices
        .into_iter()
        .map(|choice| Choice {
            value: Some(choice.value),
            label: choice.label,
            hint: choice.hint,
        })
        .collect();
    items.push(Choice {
        value: None,
        label: other.to_string(),
        hint: String::new(),
    });
    select(prompt, items)
}

pub fn select<T: Clone + Eq>(prompt: &str, items: Vec<Choice<T>>) -> Result<T, Exit> {
    if plain() {
        return select_by_number(prompt, items);
    }
    let mut select = cliclack::select(prompt);
    for item in items {
        select = select.item(item.value, item.label, item.hint);
    }
    select.interact().or_cancel()
}

fn select_by_number<T>(prompt: &str, mut items: Vec<Choice<T>>) -> Result<T, Exit> {
    let term = Term::stderr();
    let mut lines = vec![prompt.to_string()];
    for (index, item) in items.iter().enumerate() {
        let number = index + 1;
        lines.push(if item.hint.is_empty() {
            format!("  {number}. {}", item.label)
        } else {
            format!("  {number}. {} ({})", item.label, item.hint)
        });
    }
    term.write_line(&lines.join("\n")).or_cancel()?;
    loop {
        let answer = ask_line(&format!("{}: ", t("prompt-choose-number")))?;
        match number_in_range(&answer, items.len()) {
            Some(index) => return Ok(items.swap_remove(index).value),
            None => cliclack::log::error(tr(
                "prompt-invalid-number",
                &[
                    ("value", answer.trim().to_string()),
                    ("max", items.len().to_string()),
                ],
            ))
            .or_cancel()?,
        }
    }
}

fn number_in_range(answer: &str, count: usize) -> Option<usize> {
    let number: usize = answer.trim().parse().ok()?;
    (1..=count).contains(&number).then(|| number - 1)
}

fn ask_line(question: &str) -> Result<String, Exit> {
    Term::stderr().write_str(question).or_cancel()?;
    let mut line = String::new();
    let read = io::stdin().lock().read_line(&mut line).or_cancel()?;
    if read == 0 {
        return Err(cancelled());
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

fn cancelled() -> Exit {
    let _ = Term::stderr().write_line(&cancel_notice());
    Exit::Cancelled
}

fn cancel_notice() -> String {
    format!("\n{}", t("cancelled"))
}

pub fn text<V>(
    prompt: &str,
    example: &str,
    previous: Option<&str>,
    validate: V,
) -> Result<String, Exit>
where
    V: Fn(&str) -> Result<String, String> + Clone + 'static,
{
    if plain() {
        return text_by_line(prompt, example, previous, validate);
    }
    let check = validate.clone();
    let mut input = cliclack::input(prompt).required(false);
    input = match previous {
        Some(previous) => input.placeholder(previous).default_input(previous),
        None => input.placeholder(example),
    };
    let value: String = input
        .validate(move |value: &String| match required(value) {
            Ok(()) => check(value).map(|_| ()),
            Err(message) => Err(message),
        })
        .interact()
        .or_cancel()?;
    validate(&value).map_err(Exit::Failed)
}

fn text_by_line<V>(
    prompt: &str,
    example: &str,
    previous: Option<&str>,
    validate: V,
) -> Result<String, Exit>
where
    V: Fn(&str) -> Result<String, String>,
{
    let question = match previous {
        Some(previous) => tr(
            "prompt-line-previous",
            &[
                ("prompt", prompt.to_string()),
                ("value", previous.to_string()),
            ],
        ),
        None => tr(
            "prompt-line-example",
            &[
                ("prompt", prompt.to_string()),
                ("example", example.to_string()),
            ],
        ),
    };
    loop {
        let mut answer = ask_line(&format!("{question} "))?;
        if answer.trim().is_empty()
            && let Some(previous) = previous
        {
            answer = previous.to_string();
        }
        let checked = required(&answer).and_then(|()| validate(&answer));
        match checked {
            Ok(value) => return Ok(value),
            Err(message) => cliclack::log::error(message).or_cancel()?,
        }
    }
}

pub fn required(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        Err(t("field-required"))
    } else {
        Ok(())
    }
}

pub fn password(prompt: &str) -> Result<Password, Exit> {
    if plain() {
        return password_by_keys(prompt);
    }
    cliclack::password(prompt)
        .allow_empty()
        .interact()
        .map(Password::new)
        .or_cancel()
}

fn password_by_keys(prompt: &str) -> Result<Password, Exit> {
    let term = Term::stderr();
    term.write_str(&format!("{prompt}: ")).or_cancel()?;
    let mut value = Zeroizing::new(String::with_capacity(PASSWORD_CAPACITY));
    loop {
        match apply_key(&mut value, &term.read_key_raw().or_cancel()?) {
            Step::Typing => {}
            Step::Done(password) => {
                term.write_line("").or_cancel()?;
                return Ok(password);
            }
            Step::Cancelled => return Err(cancelled()),
        }
    }
}

#[derive(Debug)]
enum Step {
    Typing,
    Done(Password),
    Cancelled,
}

fn apply_key(value: &mut String, key: &Key) -> Step {
    match key {
        Key::CtrlC | Key::Char('\u{3}' | '\u{4}') => {
            value.clear();
            return Step::Cancelled;
        }
        Key::Enter | Key::Char('\r' | '\n') => {
            return Step::Done(Password::new(std::mem::take(value)));
        }
        Key::Backspace | Key::Char('\u{8}' | '\u{7f}') => {
            value.pop();
        }
        Key::Char(c) if !c.is_control() => push_erasing(value, *c),
        _ => {}
    }
    Step::Typing
}

fn push_erasing(value: &mut String, c: char) {
    if value.capacity() - value.len() < c.len_utf8() {
        let capacity = value.capacity().saturating_mul(2).max(PASSWORD_CAPACITY);
        let mut larger = String::with_capacity(capacity);
        larger.push_str(value);
        std::mem::replace(value, larger).zeroize();
    }
    value.push(c);
}

pub enum Spinner {
    Animated(cliclack::ProgressBar),
    Lines,
}

pub fn spinner(message: &str) -> Spinner {
    if animated() {
        let bar = cliclack::spinner();
        bar.start(message);
        Spinner::Animated(bar)
    } else {
        let _ = cliclack::log::step(message);
        Spinner::Lines
    }
}

impl Spinner {
    pub fn set_message(&self, message: &str) {
        match self {
            Self::Animated(bar) => bar.set_message(message),
            Self::Lines => {
                let _ = cliclack::log::step(message);
            }
        }
    }

    pub fn stop(self, message: &str) {
        self.clear();
        let _ = cliclack::log::success(message);
    }

    pub fn error(self, message: &str) {
        self.clear();
        let _ = cliclack::log::error(message);
    }

    pub fn clear(self) {
        if let Self::Animated(bar) = self {
            bar.clear();
        }
    }
}

pub fn yes_no(prompt: &str, initial: bool) -> Result<bool, Exit> {
    if plain() {
        return yes_no_by_line(prompt, initial);
    }
    cliclack::confirm(prompt)
        .initial_value(initial)
        .interact()
        .or_cancel()
}

fn yes_no_by_line(prompt: &str, initial: bool) -> Result<bool, Exit> {
    let question = tr(
        if initial {
            "prompt-yes-no-default-yes"
        } else {
            "prompt-yes-no-default-no"
        },
        &[("prompt", prompt.to_string())],
    );
    loop {
        let answer = ask_line(&format!("{question} "))?;
        match yes_or_no(&answer, initial) {
            Some(value) => return Ok(value),
            None => cliclack::log::error(t("prompt-yes-no-invalid")).or_cancel()?,
        }
    }
}

fn yes_or_no(answer: &str, initial: bool) -> Option<bool> {
    let answer = answer.trim().to_lowercase();
    if answer.is_empty() {
        return Some(initial);
    }
    let matches = |id: &str| {
        let word = t(id).to_lowercase();
        answer == word || word.chars().next().is_some_and(|c| answer == c.to_string())
    };
    if matches("answer-yes") || matches("answer-yes-unaccented") {
        Some(true)
    } else if matches("answer-no") {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_choose_options_from_one() {
        assert_eq!(number_in_range("1", 3), Some(0));
        assert_eq!(number_in_range(" 3 ", 3), Some(2));
        assert_eq!(number_in_range("0", 3), None);
        assert_eq!(number_in_range("4", 3), None);
        assert_eq!(number_in_range("dos", 3), None);
        assert_eq!(number_in_range("", 3), None);
    }

    #[test]
    fn yes_and_no_accept_words_and_letters() {
        assert_eq!(yes_or_no("s", false), Some(true));
        assert_eq!(yes_or_no("Sí", false), Some(true));
        assert_eq!(yes_or_no("si", false), Some(true));
        assert_eq!(yes_or_no("N", true), Some(false));
        assert_eq!(yes_or_no("no", true), Some(false));
        assert_eq!(yes_or_no("", true), Some(true));
        assert_eq!(yes_or_no("", false), Some(false));
        assert_eq!(yes_or_no("quizás", true), None);
    }

    fn keeps_typing(value: &mut String, key: &Key) -> bool {
        matches!(apply_key(value, key), Step::Typing)
    }

    fn finished(value: &mut String, key: &Key) -> Password {
        match apply_key(value, key) {
            Step::Done(password) => password,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn password_keys_handle_backspace_enter_and_pasted_text() {
        let mut value = String::new();
        for key in "clave".chars().map(Key::Char) {
            assert!(keeps_typing(&mut value, &key));
        }
        assert!(keeps_typing(&mut value, &Key::Backspace));
        assert!(keeps_typing(&mut value, &Key::Char('\u{7f}')));
        assert!(keeps_typing(&mut value, &Key::Char('\u{8}')));
        for key in "ñé 9".chars().map(Key::Char) {
            apply_key(&mut value, &key);
        }
        assert!(keeps_typing(&mut value, &Key::Escape));
        assert!(keeps_typing(&mut value, &Key::ArrowLeft));
        assert!(keeps_typing(&mut value, &Key::Char('\t')));
        assert_eq!(finished(&mut value, &Key::Enter).expose(), "clñé 9");
        assert!(value.is_empty());
    }

    #[test]
    fn backspace_on_an_empty_password_does_nothing() {
        let mut value = String::new();
        assert!(keeps_typing(&mut value, &Key::Backspace));
        assert_eq!(finished(&mut value, &Key::Char('\r')).expose(), "");
    }

    #[test]
    fn passwords_longer_than_the_reserved_space_stay_whole() {
        let long = "ñ".repeat(PASSWORD_CAPACITY);
        let mut value = String::new();
        for key in long.chars().map(Key::Char) {
            assert!(keeps_typing(&mut value, &key));
        }
        assert_eq!(finished(&mut value, &Key::Enter).expose(), long);
    }

    #[test]
    fn ctrl_c_cancels_the_password_as_a_key_or_as_a_character() {
        for key in [Key::CtrlC, Key::Char('\u{3}')] {
            let mut value = String::new();
            for typed in "secreta".chars().map(Key::Char) {
                apply_key(&mut value, &typed);
            }

            assert!(matches!(apply_key(&mut value, &key), Step::Cancelled));
            assert!(value.is_empty());
        }
    }

    #[test]
    fn ctrl_d_cancels_the_password_like_ctrl_c() {
        let mut value = String::new();
        for typed in "secreta".chars().map(Key::Char) {
            apply_key(&mut value, &typed);
        }

        let ctrl_d = Key::Char('\u{4}');
        assert!(matches!(apply_key(&mut value, &ctrl_d), Step::Cancelled));
        assert!(value.is_empty());
        assert!(matches!(
            apply_key(&mut String::new(), &ctrl_d),
            Step::Cancelled
        ));
    }

    #[test]
    fn cancel_notice_is_in_spanish() {
        let notice = cancel_notice();

        assert!(notice.contains("Cancelado. No se cambió nada."));
        assert!(!notice.contains("cancelled"));
    }
}
