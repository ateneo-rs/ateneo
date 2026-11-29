// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::exit::{Exit, Prompt};
use crate::i18n::t;

pub struct Choice<T> {
    pub value: T,
    pub label: String,
    pub hint: String,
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
    let mut select = cliclack::select(prompt);
    for choice in choices {
        select = select.item(Some(choice.value), choice.label, choice.hint);
    }
    select.item(None, other, "").interact().or_cancel()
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

pub fn required(value: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        Err(t("field-required"))
    } else {
        Ok(())
    }
}

pub fn password(prompt: &str) -> Result<String, Exit> {
    cliclack::password(prompt)
        .allow_empty()
        .interact()
        .or_cancel()
}

pub struct Spinner(cliclack::ProgressBar);

pub fn spinner(message: &str) -> Spinner {
    let bar = cliclack::spinner();
    bar.start(message);
    Spinner(bar)
}

impl Spinner {
    pub fn set_message(&self, message: &str) {
        self.0.set_message(message);
    }

    pub fn stop(self, message: &str) {
        self.0.clear();
        let _ = cliclack::log::success(message);
    }

    pub fn error(self, message: &str) {
        self.0.clear();
        let _ = cliclack::log::error(message);
    }

    pub fn clear(self) {
        self.0.clear();
    }
}

pub fn yes_no(prompt: &str, initial: bool) -> Result<bool, Exit> {
    cliclack::confirm(prompt)
        .initial_value(initial)
        .interact()
        .or_cancel()
}
