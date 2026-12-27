// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;
use std::time::Duration;

use ateneo_core::config::{self, DatabaseConfig, DatabaseParts};
use ateneo_core::db::detect::{self, Address};
use ateneo_core::db::{self, ConnectProblem};
use sqlx::PgPool;

use super::database::{Listing, ask_database, list_databases, type_database};
use super::{DOCKER_MARKER, Database, env_var};
use crate::exit::{Exit, Prompt, config_error, db_error};
use crate::i18n::{t, tr};
use crate::prompt::{self, Choice};

const CONNECT_ATTEMPTS: u32 = 10;
const RETRY_DELAY: Duration = Duration::from_secs(3);
const INIT_CONNECTIONS: u32 = 2;
const PROBE_TIMEOUT: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterFailure {
    Retry,
    OtherServer,
}

pub(super) async fn connect() -> Result<(PgPool, Database), Exit> {
    let docker = Path::new(DOCKER_MARKER).exists();
    if let Some(url) = config::database_url_from_env(env_var)? {
        return if let Some(pool) = connect_with_retries(&url, docker).await? {
            Ok((pool, Database::FromEnvironment { docker }))
        } else {
            cliclack::outro_cancel(t("init-db-gave-up")).or_cancel()?;
            Err(Exit::Reported)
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

fn worth_retrying(problem: Option<ConnectProblem>) -> bool {
    problem != Some(ConnectProblem::PeerAuthentication)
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
    let suggested_user = previous.map_or_else(
        || detect::suggested_user(env_var),
        |parts| parts.user.clone(),
    );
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
        password: password.expose().to_string(),
        database: String::new(),
    })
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

pub(super) async fn connect_with_retries(url: &str, docker: bool) -> Result<Option<PgPool>, Exit> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
