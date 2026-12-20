// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;
use std::time::Duration;

use ateneo_core::auth::admin::Account;
use ateneo_core::config::{self, DatabaseConfig, DatabaseParts, NewConfig};
use ateneo_core::db::detect::{self, Address};
use ateneo_core::db::{self, ConnectProblem, Incompatible};
use ateneo_core::install::{self, DatabaseSource, Install, Saved};
use ateneo_core::settings;
use sqlx::PgPool;
use sqlx::types::time::OffsetDateTime;

use crate::admin::{self, FromEnv};
use crate::exit::{Exit, Prompt, config_error, db_error, query_error};
use crate::i18n::{t, tr};
use crate::prompt::{self, Choice};
use crate::terminal::{self, is_interactive};

pub const INSTALLER_LANGUAGES: &[&str] = &["es"];
const CONNECT_ATTEMPTS: u32 = 10;
const RETRY_DELAY: Duration = Duration::from_secs(3);
const INIT_CONNECTIONS: u32 = 2;
const DOCKER_MARKER: &str = "/.dockerenv";
const PROBE_TIMEOUT: Duration = Duration::from_millis(300);
const FOREIGN_TABLES_SHOWN: usize = 5;

enum Database {
    FromEnvironment { docker: bool },
    Typed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterFailure {
    Retry,
    OtherServer,
}

struct Answers {
    domain: String,
    database: Database,
    site_language: String,
    timezone: String,
    timezone_pending: bool,
    admin: Option<Account>,
}

pub async fn run() -> Result<(), Exit> {
    admin::refuse_password_variable(env_var)?;
    let path = config::path();
    if path.exists() {
        return Err(Exit::Failed(tr(
            "init-exists",
            &[("path", path.display().to_string())],
        )));
    }
    if !is_interactive() {
        return automatic(&path).await;
    }

    cliclack::intro(t("init-intro")).or_cancel()?;

    let _installer_language = ask_installer_language()?;
    let domain = ask_domain()?;
    let (pool, database) = connect().await?;
    check_database(&pool).await?;
    let account = admin::ask(&domain).await?;
    let site_language = ask_site_language()?;
    let timezone = ask_timezone(&pool).await?;

    let answers = Answers {
        domain,
        database,
        site_language,
        timezone,
        timezone_pending: false,
        admin: Some(account),
    };

    cliclack::note(t("init-summary-title"), summary(&answers, &path)).or_cancel()?;
    if !prompt::yes_no(&t("init-confirm"), true)? {
        cliclack::outro_cancel(t("init-not-confirmed")).or_cancel()?;
        return Err(Exit::Cancelled);
    }

    finish(&pool, &answers, &path).await
}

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

async fn automatic(path: &Path) -> Result<(), Exit> {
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

fn ask_installer_language() -> Result<String, Exit> {
    let detected = sys_locale::get_locale()
        .and_then(|locale| supported_language(&locale, INSTALLER_LANGUAGES));
    ask_language("init-installer-language", INSTALLER_LANGUAGES, detected)
}

fn ask_site_language() -> Result<String, Exit> {
    ask_language(
        "init-site-language",
        settings::SITE_LANGUAGES,
        Some(settings::DEFAULT_SITE_LANGUAGE),
    )
}

fn ask_domain() -> Result<String, Exit> {
    prompt::text(
        &t("init-domain"),
        &t("init-domain-example"),
        None,
        |value| config::validate_domain(value).map_err(|err| config_error(&err)),
    )
}

fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

async fn connect() -> Result<(PgPool, Database), Exit> {
    let docker = Path::new(DOCKER_MARKER).exists();
    if let Some(url) = config::database_url_from_env(env_var)? {
        return match connect_with_retries(&url, docker).await? {
            Some(pool) => Ok((pool, Database::FromEnvironment { docker })),
            None => {
                cliclack::outro_cancel(t("init-db-gave-up")).or_cancel()?;
                Err(Exit::Reported)
            }
        };
    }

    let candidates = detect::candidates(env_var, docker);
    let mut server = ask_server(&detect::detect(&candidates, PROBE_TIMEOUT))?;

    let mut previous: Option<DatabaseParts> = None;
    loop {
        let address = match server.take() {
            Some(address) => address,
            None => prefer_ipv4(ask_address()?)?,
        };
        let mut parts = ask_credentials(&address, previous.as_ref())?;
        let previous_database = previous.as_ref().map(|parts| parts.database.clone());
        parts.database = match list_databases(&parts).await? {
            Listing::Names(names) => ask_database(names, previous_database.as_deref())?,
            Listing::Unavailable => type_database(previous_database.as_deref())?,
            Listing::Failed => {
                parts.database = previous_database.unwrap_or_default();
                server = after_failure(address)?;
                previous = Some(parts);
                continue;
            }
        };
        let url = parts.to_url();
        if let Some(pool) = try_connect(&url).await {
            return Ok((pool, Database::Typed(url)));
        }
        server = after_failure(address)?;
        previous = Some(parts);
    }
}

fn after_failure(address: Address) -> Result<Option<Address>, Exit> {
    let next = prompt::select(
        &t("init-db-failed-next"),
        vec![
            Choice {
                value: AfterFailure::Retry,
                label: t("init-db-retry"),
                hint: String::new(),
            },
            Choice {
                value: AfterFailure::OtherServer,
                label: t("init-db-other-server"),
                hint: String::new(),
            },
        ],
    )?;
    Ok(match next {
        AfterFailure::Retry => Some(address),
        AfterFailure::OtherServer => None,
    })
}

fn prefer_ipv4(address: Address) -> Result<Address, Exit> {
    match detect::ipv4_instead_of_localhost(&address, PROBE_TIMEOUT) {
        Some(ipv4) => {
            cliclack::log::info(t("init-db-localhost-replaced")).or_cancel()?;
            Ok(ipv4)
        }
        None => Ok(address),
    }
}

fn server_choices(detected: &[Address]) -> Vec<Choice<Address>> {
    let mut unique: Vec<&Address> = Vec::new();
    for address in detected {
        if !unique.contains(&address) {
            unique.push(address);
        }
    }
    unique
        .into_iter()
        .map(|address| Choice {
            value: address.clone(),
            label: format!("{}:{}", address.host, address.port),
            hint: t("hint-detected"),
        })
        .collect()
}

fn ask_server(detected: &[Address]) -> Result<Option<Address>, Exit> {
    if detected.is_empty() {
        cliclack::log::warning(t("init-db-not-found")).or_cancel()?;
        return Ok(None);
    }
    prompt::choose_or(
        &t("init-db-server"),
        server_choices(detected),
        &t("init-db-other-server"),
    )
}

enum Listing {
    Names(Vec<String>),
    Unavailable,
    Failed,
}

fn stops_listing(problem: Option<ConnectProblem>) -> bool {
    matches!(
        problem,
        Some(
            ConnectProblem::BadCredentials
                | ConnectProblem::PeerAuthentication
                | ConnectProblem::NoServer
                | ConnectProblem::ConnectionLost
                | ConnectProblem::Timeout
        )
    )
}

fn worth_retrying(problem: Option<ConnectProblem>) -> bool {
    problem != Some(ConnectProblem::PeerAuthentication)
}

async fn list_databases(parts: &DatabaseParts) -> Result<Listing, Exit> {
    let maintenance = DatabaseParts {
        database: detect::maintenance_database(env_var),
        ..parts.clone()
    };
    let spinner = prompt::spinner(&t("init-db-checking"));
    match db::list_databases(&maintenance).await {
        Ok(names) if names.is_empty() => {
            spinner.stop(&t("init-db-credentials-ok"));
            Ok(Listing::Unavailable)
        }
        Ok(names) => {
            spinner.stop(&t("init-db-credentials-ok"));
            Ok(Listing::Names(names))
        }
        Err(err) if stops_listing(err.problem()) => {
            spinner.error(&db_error(&err));
            Ok(Listing::Failed)
        }
        Err(_) => {
            spinner.clear();
            cliclack::log::warning(t("init-db-list-unavailable")).or_cancel()?;
            Ok(Listing::Unavailable)
        }
    }
}

fn database_choices(names: Vec<String>) -> Vec<Choice<String>> {
    detect::database_choices(names)
        .into_iter()
        .map(|name| Choice {
            value: name.clone(),
            label: name,
            hint: String::new(),
        })
        .collect()
}

fn ask_database(names: Vec<String>, previous: Option<&str>) -> Result<String, Exit> {
    match prompt::choose_or(
        &t("init-db-name"),
        database_choices(names),
        &t("init-db-other-name"),
    )? {
        Some(name) => Ok(name),
        None => type_database(previous),
    }
}

fn type_database(previous: Option<&str>) -> Result<String, Exit> {
    let suggested = previous
        .filter(|name| !name.is_empty())
        .unwrap_or(detect::SUGGESTED_NAME);
    prompt::text(
        &t("init-db-name"),
        &t("init-db-name-example"),
        Some(suggested),
        |value| config::validate_name("database.name", value).map_err(|err| config_error(&err)),
    )
}

fn ask_address() -> Result<Address, Exit> {
    let suggested = detect::default_address();
    let host = prompt::text(
        &t("init-db-host"),
        &t("init-db-host-example"),
        Some(&suggested.host),
        |value| config::validate_host(value).map_err(|err| config_error(&err)),
    )?;
    let port = prompt::text(
        &t("init-db-port"),
        &t("init-db-port-example"),
        Some(&suggested.port.to_string()),
        |value| {
            config::validate_port(value)
                .map(|port| port.to_string())
                .map_err(|err| config_error(&err))
        },
    )?;
    Ok(Address {
        host,
        port: config::validate_port(&port)?,
    })
}

fn ask_credentials(
    address: &Address,
    previous: Option<&DatabaseParts>,
) -> Result<DatabaseParts, Exit> {
    let suggested_user = previous
        .map(|parts| parts.user.clone())
        .unwrap_or_else(|| detect::suggested_user(env_var));
    let user = prompt::text(
        &t("init-db-user"),
        &t("init-db-user-example"),
        Some(&suggested_user),
        |value| config::validate_name("database.user", value).map_err(|err| config_error(&err)),
    )?;
    let password = prompt::password(&t("init-db-password"))?;
    Ok(DatabaseParts {
        host: address.host.clone(),
        port: address.port,
        user,
        password,
        database: String::new(),
    })
}

async fn check_database(pool: &PgPool) -> Result<(), Exit> {
    let inspection = db::inspect(pool)
        .await
        .map_err(|err| Exit::Failed(query_error(&err)))?;
    let Err(problem) = inspection.check() else {
        return Ok(());
    };
    cliclack::log::error(incompatible(&problem)).or_cancel()?;
    cliclack::outro_cancel(t("init-db-stopped")).or_cancel()?;
    Err(Exit::Reported)
}

pub fn incompatible(problem: &Incompatible) -> String {
    match problem {
        Incompatible::OldServer { version } => tr(
            "init-db-old-server",
            &[
                ("version", version.clone()),
                ("minimum", db::MIN_SERVER_MAJOR.to_string()),
            ],
        ),
        Incompatible::ForeignTables(tables) => {
            let mut shown: Vec<String> =
                tables.iter().take(FOREIGN_TABLES_SHOWN).cloned().collect();
            if tables.len() > FOREIGN_TABLES_SHOWN {
                shown.push(tr(
                    "init-db-foreign-more",
                    &[("count", (tables.len() - FOREIGN_TABLES_SHOWN).to_string())],
                ));
            }
            tr("init-db-foreign-tables", &[("tables", shown.join(", "))])
        }
    }
}

async fn try_connect(url: &str) -> Option<PgPool> {
    let spinner = prompt::spinner(&t("init-db-testing"));
    match db::connect(&database(url)).await {
        Ok(pool) => {
            spinner.stop(&t("init-db-ok"));
            Some(pool)
        }
        Err(err) => {
            spinner.error(&db_error(&err));
            None
        }
    }
}

async fn connect_with_retries(url: &str, docker: bool) -> Result<Option<PgPool>, Exit> {
    let config = database(&config::validate_database_url(url)?);
    let spinner = prompt::spinner(&if docker {
        t("init-db-docker")
    } else {
        t("init-db-environment")
    });

    let mut attempt = 1;
    loop {
        match db::connect(&config).await {
            Ok(pool) => {
                spinner.stop(&t("init-db-ok"));
                return Ok(Some(pool));
            }
            Err(err) if attempt >= CONNECT_ATTEMPTS || !worth_retrying(err.problem()) => {
                spinner.error(&db_error(&err));
                return Ok(None);
            }
            Err(_) => {
                spinner.set_message(&tr(
                    "init-db-retrying",
                    &[
                        ("attempt", (attempt + 1).to_string()),
                        ("total", CONNECT_ATTEMPTS.to_string()),
                    ],
                ));
                tokio::time::sleep(RETRY_DELAY).await;
                attempt += 1;
            }
        }
    }
}

fn database(url: &str) -> DatabaseConfig {
    DatabaseConfig {
        url: url.to_string(),
        max_connections: INIT_CONNECTIONS,
    }
}

async fn ask_timezone(pool: &PgPool) -> Result<String, Exit> {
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

fn summary(answers: &Answers, path: &Path) -> String {
    let database = match &answers.database {
        Database::FromEnvironment { docker: true } => t("init-summary-db-docker"),
        Database::FromEnvironment { docker: false } => t("init-summary-db-environment"),
        Database::Typed(url) => config::redact_url(url),
    };
    let mut lines = vec![
        tr("init-summary-domain", &[("value", answers.domain.clone())]),
        tr("init-summary-database", &[("value", database)]),
    ];
    lines.extend(answers.admin.as_ref().map(admin::summary));
    lines.extend([
        tr(
            "init-summary-site-language",
            &[("value", language_name(&answers.site_language))],
        ),
        tr(
            "init-summary-timezone",
            &[("value", answers.timezone.clone())],
        ),
        tr(
            "init-summary-file",
            &[("value", path.display().to_string())],
        ),
    ]);
    lines.join("\n")
}

async fn finish(pool: &PgPool, answers: &Answers, path: &Path) -> Result<(), Exit> {
    let spinner = prompt::spinner(&t("init-migrating"));
    if let Err(err) = db::migrate(pool).await {
        spinner.error(&db_error(&err));
        return failed();
    }
    spinner.stop(&t("init-migrated"));

    let spinner = prompt::spinner(&t("init-saving"));
    let saved = match save(pool, answers).await {
        Ok(Saved::EmailTaken) => {
            spinner.error(&t("init-email-taken"));
            return failed();
        }
        Ok(saved) => saved,
        Err(err) => {
            spinner.error(&query_error(&err));
            return failed();
        }
    };

    let new_config = NewConfig {
        domain: answers.domain.clone(),
        database_url: match &answers.database {
            Database::Typed(url) => Some(url.clone()),
            Database::FromEnvironment { .. } => None,
        },
    };
    if let Err(err) = config::create_new(path, &new_config.to_toml()) {
        spinner.error(&config_error(&err));
        return failed();
    }
    if let Err(err) = config::ensure_encryption_key(path) {
        spinner.error(&config_error(&err));
        return failed();
    }
    spinner.stop(&tr("init-saved", &[("path", path.display().to_string())]));

    let closing = match saved {
        Saved::WithAdmin { .. } => {
            format!("{} {}", t("init-done-with-admin"), admin::done_reminder())
        }
        Saved::Installed | Saved::EmailTaken => t("init-next-step"),
    };
    cliclack::outro(closing).or_cancel()?;
    Ok(())
}

async fn save(pool: &PgPool, answers: &Answers) -> sqlx::Result<Saved> {
    let database = match answers.database {
        Database::FromEnvironment { docker: true } => DatabaseSource::Docker,
        Database::FromEnvironment { docker: false } => DatabaseSource::Environment,
        Database::Typed(_) => DatabaseSource::File,
    };
    install::save(
        pool,
        &Install {
            domain: answers.domain.clone(),
            database,
            site_language: answers.site_language.clone(),
            timezone: answers.timezone.clone(),
            timezone_pending: answers.timezone_pending,
        },
        answers.admin.as_ref(),
        OffsetDateTime::now_utc(),
    )
    .await
}

fn failed() -> Result<(), Exit> {
    cliclack::outro_cancel(t("init-failed")).or_cancel()?;
    Err(Exit::Reported)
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
    fn old_server_message_names_both_versions() {
        let message = incompatible(&Incompatible::OldServer {
            version: "14.12".into(),
        });

        assert!(message.contains("14.12"));
        assert!(message.contains(&db::MIN_SERVER_MAJOR.to_string()));
    }

    #[test]
    fn old_server_message_explains_how_to_install_from_pgdg() {
        let message = incompatible(&Incompatible::OldServer {
            version: "14.12".into(),
        });

        assert!(message.contains("PGDG"));
        assert!(message.contains("sudo /usr/share/postgresql-common/pgdg/apt.postgresql.org.sh"));
        assert!(message.contains("\n  sudo apt install -y postgresql-17\n"));
        assert!(message.contains("https://www.postgresql.org/download/"));
    }

    #[test]
    fn foreign_tables_message_lists_only_a_few() {
        let tables: Vec<String> = (1..=8).map(|n| format!("public.tabla{n}")).collect();

        let message = incompatible(&Incompatible::ForeignTables(tables));

        assert!(message.contains("public.tabla1"));
        assert!(message.contains("public.tabla5"));
        assert!(!message.contains("public.tabla6"));
        assert!(message.contains("3"));
    }

    #[test]
    fn detected_servers_are_listed_with_a_hint_outside_the_value() {
        let detected = vec![
            Address::new("db.ejemplo.edu", 6543),
            Address::new("localhost", 5432),
        ];

        let choices = server_choices(&detected);

        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].value, detected[0]);
        assert_eq!(choices[0].label, "db.ejemplo.edu:6543");
        assert_eq!(choices[1].label, "localhost:5432");
        assert!(
            choices
                .iter()
                .all(|choice| choice.hint == t("hint-detected"))
        );
        assert!(!choices[0].label.contains(&choices[0].hint));
    }

    #[test]
    fn repeated_servers_are_listed_once() {
        let detected = vec![
            Address::new("127.0.0.1", 5432),
            Address::new("127.0.0.1", 5432),
            Address::new("127.0.0.1", 6543),
        ];

        let labels: Vec<String> = server_choices(&detected)
            .into_iter()
            .map(|choice| choice.label)
            .collect();

        assert_eq!(labels, ["127.0.0.1:5432", "127.0.0.1:6543"]);
    }

    #[test]
    fn localhost_notice_explains_why() {
        let message = t("init-db-localhost-replaced");

        assert!(message.contains("127.0.0.1"));
        assert!(message.contains("localhost"));
        assert!(message.contains("::1"));
    }

    #[test]
    fn ateneo_database_comes_first() {
        let names = vec!["biblioteca".into(), "ateneo".into(), "postgres".into()];

        let choices = database_choices(names);

        let labels: Vec<&str> = choices.iter().map(|choice| choice.label.as_str()).collect();
        assert_eq!(labels, ["ateneo", "biblioteca", "postgres"]);
        assert!(choices.iter().all(|choice| choice.hint.is_empty()));
    }

    #[test]
    fn credential_and_server_errors_stop_before_asking_the_database() {
        assert!(stops_listing(Some(ConnectProblem::BadCredentials)));
        assert!(stops_listing(Some(ConnectProblem::PeerAuthentication)));
        assert!(stops_listing(Some(ConnectProblem::NoServer)));
        assert!(stops_listing(Some(ConnectProblem::ConnectionLost)));
        assert!(stops_listing(Some(ConnectProblem::Timeout)));
        assert!(!stops_listing(Some(ConnectProblem::DatabaseMissing)));
        assert!(!stops_listing(Some(ConnectProblem::Other)));
        assert!(!stops_listing(None));
    }

    #[test]
    fn peer_errors_are_not_retried() {
        assert!(!worth_retrying(Some(ConnectProblem::PeerAuthentication)));
        assert!(worth_retrying(Some(ConnectProblem::NoServer)));
        assert!(worth_retrying(Some(ConnectProblem::Timeout)));
        assert!(worth_retrying(None));
    }

    #[test]
    fn peer_message_explains_and_suggests_tcp() {
        let message = crate::exit::connect_problem(ConnectProblem::PeerAuthentication);

        assert!(message.contains("Peer authentication failed"));
        assert!(message.contains("contraseña"));
        assert!(message.contains("127.0.0.1"));
    }

    #[test]
    fn connection_lost_message_says_what_to_do() {
        let message = crate::exit::connect_problem(ConnectProblem::ConnectionLost);

        assert!(message.contains("Vuelve a intentarlo"));
        assert!(message.contains("registro (log) de PostgreSQL"));
        assert_ne!(message, t("db-error-no-server"));
    }

    #[test]
    fn database_select_ends_with_write_another() {
        assert_eq!(t("init-db-other-name"), "Escribir otra");
        assert_eq!(t("init-db-other-server"), "Usar otro servidor");
        assert_eq!(t("init-db-server"), "Servidor PostgreSQL");
    }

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

    #[test]
    fn without_detection_lists_available_languages_without_hints() {
        let choices = language_choices(&["es"], None);

        assert_eq!(choices.len(), 1);
        assert!(choices[0].hint.is_empty());
    }
}
