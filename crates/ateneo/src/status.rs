// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;
use std::time::{Duration, Instant};

use ateneo_core::auth::two_factor;
use ateneo_core::config::{self, Config, FileAccess};
use ateneo_core::db;
use ateneo_core::settings;

use crate::exit::{Exit, config_error, db_error, query_error};
use crate::i18n::{t, tr, tr_count};

const SLOW_CONNECTION: Duration = Duration::from_secs(1);
#[cfg(windows)]
const SYSTEM_SID: &str = "S-1-5-18";
#[cfg(windows)]
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";

pub async fn run() -> Result<(), Exit> {
    let config = Config::load()?;

    println!(
        "{}",
        tr(
            "status-title",
            &[("version", env!("CARGO_PKG_VERSION").to_string())]
        )
    );
    println!(
        "{}",
        tr(
            "status-config-file",
            &[("path", config::path().display().to_string())]
        )
    );
    println!(
        "{}",
        tr("status-domain", &[("value", config.domain.clone())])
    );
    println!(
        "{}",
        tr(
            "status-database",
            &[("value", config::redact_url(&config.database.url))]
        )
    );
    if let Some(warning) = access_warning(&config::path()) {
        println!("{warning}");
    }

    let started = Instant::now();
    let connected = db::connect(&config.database).await;
    let elapsed = started.elapsed();
    let pool = match connected {
        Ok(pool) => pool,
        Err(err) => {
            println!(
                "{}",
                tr("status-connection-failed", &[("detail", db_error(&err))])
            );
            return Err(Exit::Reported);
        }
    };

    let status = match db::status(&pool).await {
        Ok(status) => status,
        Err(err) => {
            println!(
                "{}",
                tr("status-connection-failed", &[("detail", query_error(&err))])
            );
            return Err(Exit::Reported);
        }
    };
    println!(
        "{}",
        tr(
            "status-connection-ok",
            &[("version", status.server_version.clone())]
        )
    );
    if slow_localhost(
        cfg!(windows),
        db::uses_localhost(&config.database.url),
        elapsed,
    ) {
        println!("{}", slow_localhost_warning(elapsed));
    }

    println!();
    println!(
        "{}",
        tr(
            "status-migrations-applied",
            &[("count", status.applied.len().to_string())]
        )
    );
    for migration in &status.applied {
        let id = if migration.success {
            "status-migration-ok"
        } else {
            "status-migration-failed"
        };
        println!(
            "{}",
            tr(
                id,
                &[
                    ("version", format!("{:04}", migration.version)),
                    ("description", migration.description.clone()),
                    ("date", migration.installed_on.clone()),
                ]
            )
        );
    }

    if status.pending.is_empty() {
        println!("{}", t("status-migrations-none-pending"));
    } else {
        println!(
            "{}",
            tr(
                "status-migrations-pending",
                &[("count", status.pending.len().to_string())]
            )
        );
        for migration in &status.pending {
            println!(
                "{}",
                tr(
                    "status-migration-pending",
                    &[
                        ("version", format!("{:04}", migration.version)),
                        ("description", migration.description.clone()),
                    ]
                )
            );
        }
        println!("{}", t("status-migrations-hint"));
        return Ok(());
    }

    let state = settings::get_text(&pool, settings::SITE_STATE).await?;
    println!();
    println!(
        "{}",
        tr("status-site-state", &[("value", site_state(state))])
    );
    let timezone = settings::get_text(&pool, settings::SITE_TIMEZONE)
        .await?
        .unwrap_or_else(|| t("value-none"));
    if settings::timezone_pending(&pool).await? {
        println!("{}", tr("status-timezone-pending", &[("value", timezone)]));
    } else {
        println!("{}", tr("status-timezone", &[("value", timezone)]));
    }

    let path = config::path();
    let key = match config::encryption_key(&path) {
        Ok(key) => key,
        Err(err) => {
            println!(
                "{}",
                warning(tr(
                    "status-encryption-key-invalid",
                    &[("detail", config_error(&err))]
                ))
            );
            None
        }
    };
    let unreadable = two_factor::unreadable_seeds(&pool, key.as_ref()).await?;
    if unreadable > 0 {
        println!(
            "{}",
            warning(tr_count(
                "status-two-factor-key-missing",
                unreadable,
                &[("path", path.display().to_string())]
            ))
        );
    }
    Ok(())
}

fn warning(message: String) -> String {
    tr("warning-line", &[("message", message)])
}

fn slow_localhost(windows: bool, localhost: bool, elapsed: Duration) -> bool {
    windows && localhost && elapsed > SLOW_CONNECTION
}

fn slow_localhost_warning(elapsed: Duration) -> String {
    tr(
        "warning-line",
        &[(
            "message",
            tr(
                "status-slow-localhost",
                &[("ms", elapsed.as_millis().to_string())],
            ),
        )],
    )
}

fn access_warning(path: &Path) -> Option<String> {
    let message = match config::file_access(path) {
        Ok(Some(access)) => open_message(path, access)?,
        Ok(None) => return None,
        Err(err) => tr(
            "status-config-access-unknown",
            &[
                ("path", path.display().to_string()),
                ("detail", err.to_string()),
            ],
        ),
    };
    Some(tr("warning-line", &[("message", message)]))
}

fn open_message(path: &Path, access: FileAccess) -> Option<String> {
    let path = path.display().to_string();
    match access {
        FileAccess::Private => None,
        #[cfg(windows)]
        FileAccess::Open { readers, user } => {
            let names = if readers.is_empty() {
                t("status-config-everyone")
            } else {
                readers
                    .iter()
                    .map(|reader| reader.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let command = icacls_command(&path, &readers, &user);
            Some(tr(
                "status-config-open-windows",
                &[("path", path), ("readers", names), ("command", command)],
            ))
        }
        #[cfg(unix)]
        FileAccess::Open { mode } => {
            let command = format!("chmod 600 \"{path}\"");
            Some(tr(
                "status-config-open-unix",
                &[
                    ("path", path),
                    ("mode", format!("{mode:o}")),
                    ("command", command),
                ],
            ))
        }
    }
}

#[cfg(windows)]
fn icacls_command(path: &str, readers: &[config::Reader], user: &str) -> String {
    let mut command = format!("icacls \"{path}\" /inheritance:r");
    let removed: Vec<String> = readers
        .iter()
        .filter(|reader| !reader.sid.is_empty())
        .map(|reader| format!("\"*{}\"", reader.sid))
        .collect();
    if !removed.is_empty() {
        command.push_str(" /remove:g ");
        command.push_str(&removed.join(" "));
    }
    command.push_str(&format!(
        " /grant:r \"{user}:F\" \"*{SYSTEM_SID}:F\" \"*{ADMINISTRATORS_SID}:F\""
    ));
    command
}

fn site_state(state: Option<String>) -> String {
    match state.as_deref() {
        Some("install_incomplete") => t("site-state-install-incomplete"),
        Some("fresh") => t("site-state-fresh"),
        Some("published") => t("site-state-published"),
        Some("under_construction") => t("site-state-under-construction"),
        Some(other) => other.to_string(),
        None => t("value-none"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_only_for_slow_localhost_on_windows() {
        let slow = Duration::from_millis(2100);
        let fast = Duration::from_millis(40);

        assert!(slow_localhost(true, true, slow));
        assert!(!slow_localhost(true, true, fast));
        assert!(!slow_localhost(true, true, SLOW_CONNECTION));
        assert!(!slow_localhost(true, false, slow));
        assert!(!slow_localhost(false, true, slow));
    }

    #[test]
    fn slow_localhost_warning_suggests_ipv4() {
        let warning = slow_localhost_warning(Duration::from_millis(2100));

        assert!(warning.starts_with("Aviso: "));
        assert!(warning.contains("2100 ms"));
        assert!(warning.contains("127.0.0.1"));
    }

    #[test]
    fn a_private_file_has_no_message() {
        assert_eq!(
            open_message(Path::new("ateneo.toml"), FileAccess::Private),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_message_names_the_readers_and_quotes_the_real_user() {
        let message = open_message(
            Path::new(r"C:\Ateneo\ateneo.toml"),
            FileAccess::Open {
                readers: vec![
                    config::Reader {
                        name: r"BUILTIN\Usuarios".to_string(),
                        sid: "S-1-5-32-545".to_string(),
                    },
                    config::Reader {
                        name: "Todos".to_string(),
                        sid: "S-1-1-0".to_string(),
                    },
                ],
                user: r"EQUIPO\james".to_string(),
            },
        )
        .unwrap();

        assert!(message.contains(r"BUILTIN\Usuarios, Todos"), "{message}");
        assert!(
            message.ends_with(
                r#"icacls "C:\Ateneo\ateneo.toml" /inheritance:r /remove:g "*S-1-5-32-545" "*S-1-1-0" /grant:r "EQUIPO\james:F" "*S-1-5-18:F" "*S-1-5-32-544:F""#
            ),
            "{message}"
        );
        assert!(!message.contains("$env:"), "{message}");
    }

    #[cfg(windows)]
    #[test]
    fn a_file_without_permission_list_is_readable_by_everyone() {
        let message = open_message(
            Path::new("ateneo.toml"),
            FileAccess::Open {
                readers: Vec::new(),
                user: r"EQUIPO\james".to_string(),
            },
        )
        .unwrap();

        assert!(message.contains("todos"), "{message}");
        assert!(
            message.ends_with(
                r#"icacls "ateneo.toml" /inheritance:r /grant:r "EQUIPO\james:F" "*S-1-5-18:F" "*S-1-5-32-544:F""#
            ),
            "{message}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_unix_message_shows_the_mode_and_chmod() {
        let message = open_message(
            Path::new("/etc/ateneo/ateneo.toml"),
            FileAccess::Open { mode: 0o644 },
        )
        .unwrap();

        assert!(message.contains("644"), "{message}");
        assert!(
            message.contains(r#"chmod 600 "/etc/ateneo/ateneo.toml""#),
            "{message}"
        );
    }
}
