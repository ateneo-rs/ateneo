// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use ateneo_core::config;
use ateneo_core::settings;
use sqlx::PgPool;

use crate::exit::{Exit, Prompt, config_error};
use crate::i18n::{t, tr};
use crate::prompt::{self, Choice};

pub const INSTALLER_LANGUAGES: &[&str] = &["es"];

pub fn supported_language(locale: &str, available: &[&'static str]) -> Option<&'static str> {
    let code = locale
        .split(['-', '_', '.', '@'])
        .next()?
        .to_ascii_lowercase();
    available
        .iter()
        .copied()
        .find(|candidate| *candidate == code)
}

pub fn language_name(code: &str) -> String {
    match code {
        "es" => t("language-es"),
        other => other.to_string(),
    }
}

fn language_choices(available: &[&'static str], detected: Option<&str>) -> Vec<Choice<String>> {
    let mut codes: Vec<&str> = available.to_vec();
    if let Some(detected) = detected {
        codes.retain(|code| *code != detected);
        codes.insert(0, detected);
    }
    codes
        .into_iter()
        .map(|code| Choice {
            value: code.to_string(),
            label: language_name(code),
            hint: if Some(code) == detected {
                t("hint-detected")
            } else {
                String::new()
            },
        })
        .collect()
}

fn ask_language(
    prompt_id: &str,
    available: &[&'static str],
    detected: Option<&str>,
) -> Result<String, Exit> {
    prompt::select(&t(prompt_id), language_choices(available, detected))
}

pub fn language_list(available: &[&str]) -> String {
    available
        .iter()
        .map(|code| format!("{code} ({})", language_name(code)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn ask_installer_language() -> Result<String, Exit> {
    let detected = sys_locale::get_locale()
        .and_then(|locale| supported_language(&locale, INSTALLER_LANGUAGES));
    ask_language("init-installer-language", INSTALLER_LANGUAGES, detected)
}

pub(super) fn ask_site_language() -> Result<String, Exit> {
    ask_language(
        "init-site-language",
        settings::SITE_LANGUAGES,
        Some(settings::DEFAULT_SITE_LANGUAGE),
    )
}

pub(super) fn ask_domain() -> Result<String, Exit> {
    prompt::text(
        &t("init-domain"),
        &t("init-domain-example"),
        None,
        |value| config::validate_domain(value).map_err(|err| config_error(&err)),
    )
}

pub(super) async fn ask_timezone(pool: &PgPool) -> Result<String, Exit> {
    let mut choices = Vec::new();
    if let Ok(detected) = iana_time_zone::get_timezone()
        && settings::is_timezone(pool, &detected).await?
    {
        choices.push(Choice {
            value: detected.clone(),
            label: detected,
            hint: t("hint-detected"),
        });
    }
    if let Some(zone) = prompt::choose(&t("init-timezone"), choices)? {
        return Ok(zone);
    }

    loop {
        let zone = prompt::text(
            &t("init-timezone"),
            &t("init-timezone-example"),
            None,
            |value| Ok(value.trim().to_string()),
        )?;
        if settings::is_timezone(pool, &zone).await? {
            return Ok(zone);
        }
        cliclack::log::error(tr("init-timezone-invalid", &[("zone", zone)])).or_cancel()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_languages_from_system_locales() {
        assert_eq!(supported_language("es-EC", &["es"]), Some("es"));
        assert_eq!(supported_language("es_EC.UTF-8", &["es"]), Some("es"));
        assert_eq!(supported_language("ES", &["es"]), Some("es"));
        assert_eq!(supported_language("en-US", &["es"]), None);
        assert_eq!(supported_language("", &["es"]), None);
    }

    #[test]
    fn detected_language_comes_first_and_is_only_a_hint() {
        let choices = language_choices(&["en", "es"], Some("es"));

        assert_eq!(choices[0].value, "es");
        assert_eq!(choices[0].label, language_name("es"));
        assert!(!choices[0].hint.is_empty());
        assert!(!choices[0].value.contains(&choices[0].hint));
        assert_eq!(choices[1].value, "en");
        assert!(choices[1].hint.is_empty());
    }

    #[test]
    fn without_detection_lists_available_languages_without_hints() {
        let choices = language_choices(&["es"], None);

        assert_eq!(choices.len(), 1);
        assert!(choices[0].hint.is_empty());
    }
}
