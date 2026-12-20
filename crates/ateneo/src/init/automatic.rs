// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;

use ateneo_core::config;
use ateneo_core::settings;
use sqlx::PgPool;

use super::database::check_database;
use super::finish::{finish, summary};
use super::server::connect_with_retries;
use super::{Answers, DOCKER_MARKER, Database, env_var};
use crate::admin::{self, FromEnv};
use crate::exit::{Exit, Prompt};
use crate::i18n::{t, tr};
use crate::terminal;

fn missing_variables(env: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let set = |name: &str| config::env_value(&env, name).is_some();
    let mut missing = Vec::new();
    if !set(config::ENV_DOMAIN) {
        missing.push(config::ENV_DOMAIN.to_string());
    }
    if !set(config::ENV_DATABASE_URL) && !set(config::ENV_DATABASE_URL_FILE) {
        missing.push(tr(
            "init-auto-either",
            &[
                ("first", config::ENV_DATABASE_URL.to_string()),
                ("second", config::ENV_DATABASE_URL_FILE.to_string()),
            ],
        ));
    }
    if let FromEnv::Missing(variables) = admin::from_env(&env) {
        missing.extend(variables.into_iter().map(str::to_string));
    }
    missing
}

fn missing_message(missing: &[String]) -> String {
    missing_text(terminal::no_terminal_message("init"), missing)
}

fn missing_text(reason: Option<String>, missing: &[String]) -> String {
    let list = tr("init-auto-missing", &[("variables", missing.join(", "))]);
    match reason {
        Some(reason) => format!("{reason}\n{list}"),
        None => format!("{list}\n{}", t("init-no-terminal")),
    }
}

pub(super) async fn automatic(path: &Path) -> Result<(), Exit> {
    let missing = missing_variables(env_var);
    if !missing.is_empty() {
        return Err(Exit::Failed(missing_message(&missing)));
    }
    let domain = config::validate_domain(
        &config::env_value(env_var, config::ENV_DOMAIN).unwrap_or_default(),
    )?;
    let site_language = config::site_language_from_env(env_var)?;
    let zone = config::timezone_from_env(env_var, iana_time_zone::get_timezone().ok());
    let url = config::validate_database_url(
        &config::database_url_from_env(env_var)?.unwrap_or_default(),
    )?;
    let account = match admin::from_env(env_var) {
        FromEnv::Set(variables) => Some(admin::from_variables(&variables, &domain).await?),
        FromEnv::Unset | FromEnv::Missing(_) => None,
    };

    cliclack::intro(t("init-intro")).or_cancel()?;
    let docker = Path::new(DOCKER_MARKER).exists();
    let Some(pool) = connect_with_retries(&url, docker).await? else {
        cliclack::outro_cancel(t("init-db-gave-up")).or_cancel()?;
        return Err(Exit::Reported);
    };
    check_database(&pool).await?;
    let (timezone, timezone_pending) = automatic_timezone(&pool, zone).await?;

    let answers = Answers {
        domain,
        database: Database::FromEnvironment { docker },
        site_language,
        timezone,
        timezone_pending,
        admin: account,
    };
    cliclack::note(t("init-summary-title"), summary(&answers, path)).or_cancel()?;
    finish(&pool, &answers, path).await
}

async fn automatic_timezone(pool: &PgPool, zone: config::Timezone) -> Result<(String, bool), Exit> {
    if zone.source != config::TimezoneSource::Fallback
        && settings::is_timezone(pool, &zone.name).await?
    {
        return Ok((zone.name, false));
    }
    let detected = match zone.source {
        config::TimezoneSource::Environment => {
            cliclack::outro_cancel(tr("init-timezone-invalid", &[("zone", zone.name)]))
                .or_cancel()?;
            return Err(Exit::Reported);
        }
        config::TimezoneSource::System => Some(zone.name),
        config::TimezoneSource::Fallback => None,
    };
    cliclack::log::warning(fallback_notice(detected.as_deref())).or_cancel()?;
    Ok((settings::DEFAULT_TIMEZONE.to_string(), true))
}

fn fallback_notice(detected: Option<&str>) -> String {
    let reason = match detected {
        Some(zone) => tr("init-timezone-unknown", &[("zone", zone.to_string())]),
        None => t("init-timezone-not-detected"),
    };
    format!("{reason} {}", t("init-timezone-how-to-change"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_mode_lists_the_missing_variables() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.to_string())
            }
        };
        let database = tr(
            "init-auto-either",
            &[
                ("first", "ATENEO_DATABASE_URL".to_string()),
                ("second", "ATENEO_DATABASE_URL_FILE".to_string()),
            ],
        );

        assert_eq!(
            missing_variables(env(&[])),
            vec!["ATENEO_DOMAIN".to_string(), database.clone()]
        );
        assert_eq!(
            missing_variables(env(&[("ATENEO_DOMAIN", "a.edu")])),
            vec![database.clone()]
        );
        assert_eq!(
            missing_variables(env(&[("ATENEO_DOMAIN", " "), ("ATENEO_DATABASE_URL", "x")])),
            vec!["ATENEO_DOMAIN".to_string()]
        );
        assert!(
            missing_variables(env(&[
                ("ATENEO_DOMAIN", "a.edu"),
                ("ATENEO_DATABASE_URL_FILE", "/run/secrets/db")
            ]))
            .is_empty()
        );
        assert_eq!(
            missing_variables(env(&[
                ("ATENEO_DOMAIN", "a.edu"),
                ("ATENEO_DATABASE_URL", ""),
                ("ATENEO_DATABASE_URL_FILE", " ")
            ])),
            vec![database.clone()]
        );
        assert!(
            missing_variables(env(&[
                ("ATENEO_DOMAIN", "a.edu"),
                ("ATENEO_DATABASE_URL", ""),
                ("ATENEO_DATABASE_URL_FILE", "/run/secrets/db")
            ]))
            .is_empty()
        );
        assert_eq!(
            missing_variables(env(&[
                ("ATENEO_DOMAIN", "a.edu"),
                ("ATENEO_DATABASE_URL", "x"),
                ("ATENEO_ADMIN_EMAIL", "admin@a.edu")
            ])),
            vec![
                "ATENEO_ADMIN_NAME".to_string(),
                "ATENEO_ADMIN_PASSWORD_FILE".to_string()
            ]
        );
        assert!(
            missing_variables(env(&[
                ("ATENEO_DOMAIN", "a.edu"),
                ("ATENEO_DATABASE_URL", "x"),
                ("ATENEO_ADMIN_NAME", "Ana"),
                ("ATENEO_ADMIN_EMAIL", "admin@a.edu"),
                ("ATENEO_ADMIN_PASSWORD_FILE", "/run/secrets/admin")
            ]))
            .is_empty()
        );
    }

    #[test]
    fn a_known_reason_replaces_the_docker_hint() {
        let missing = vec!["ATENEO_DOMAIN".to_string()];
        let reason = terminal::reason_message(terminal::Reason::Ise, "init");

        let with_reason = missing_text(reason.clone(), &missing);
        assert!(with_reason.starts_with(reason.as_deref().unwrap_or_default()));
        assert!(with_reason.contains("Faltan: ATENEO_DOMAIN."));
        assert!(!with_reason.contains("docker compose exec"));

        let without_reason = missing_text(None, &missing);
        assert!(without_reason.contains("Faltan: ATENEO_DOMAIN."));
        assert!(without_reason.contains("docker compose exec -it ateneo ateneo init"));
    }

    #[test]
    fn timezone_fallback_says_why_and_how_to_change_it() {
        let not_detected = fallback_notice(None);
        assert!(not_detected.contains("No se pudo detectar"));
        assert!(not_detected.contains("UTC"));
        assert!(not_detected.contains("pendiente"));
        assert!(not_detected.contains("ateneo config set site.timezone"));

        let unknown = fallback_notice(Some("America/Nueva_Zona"));
        assert!(unknown.contains("America/Nueva_Zona"));
        assert!(unknown.contains("PostgreSQL no la conoce"));
        assert!(unknown.contains("UTC"));
        assert!(unknown.contains("pendiente"));
        assert!(unknown.contains("ateneo config set site.timezone"));
        assert!(!unknown.contains("No se pudo detectar"));
    }
}
