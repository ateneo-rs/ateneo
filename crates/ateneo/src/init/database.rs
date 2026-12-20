// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use ateneo_core::config::{self, DatabaseParts};
use ateneo_core::db::detect;
use ateneo_core::db::{self, ConnectProblem, Incompatible};
use sqlx::PgPool;

use super::env_var;
use crate::exit::{Exit, Prompt, config_error, db_error, query_error};
use crate::i18n::{t, tr};
use crate::prompt::{self, Choice};

const FOREIGN_TABLES_SHOWN: usize = 5;

pub(super) enum Listing {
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

pub(super) async fn list_databases(parts: &DatabaseParts) -> Result<Listing, Exit> {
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

pub(super) fn ask_database(names: Vec<String>, previous: Option<&str>) -> Result<String, Exit> {
    match prompt::choose_or(
        &t("init-db-name"),
        database_choices(names),
        &t("init-db-other-name"),
    )? {
        Some(name) => Ok(name),
        None => type_database(previous),
    }
}

pub(super) fn type_database(previous: Option<&str>) -> Result<String, Exit> {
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

pub(super) async fn check_database(pool: &PgPool) -> Result<(), Exit> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn database_select_ends_with_write_another() {
        assert_eq!(t("init-db-other-name"), "Escribir otra");
        assert_eq!(t("init-db-other-server"), "Usar otro servidor");
        assert_eq!(t("init-db-server"), "Servidor PostgreSQL");
    }
}
