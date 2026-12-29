// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;
use std::time::{Duration, Instant};

use ateneo_core::auth::mfa::{self, RequiredAccount, State};
use ateneo_core::auth::two_factor;
use ateneo_core::config::{self, Config, FileAccess};
use ateneo_core::db;
use ateneo_core::module::LIMIT;
use ateneo_core::settings;
use sqlx::PgPool;
use sqlx::types::time::OffsetDateTime;
use tokio::time::timeout;

use crate::exit::{Exit, config_error, db_error, query_error};
use crate::i18n::{t, tr, tr_count};
use crate::overview;
use crate::terminal::marks;

const SLOW_CONNECTION: Duration = Duration::from_secs(1);
const PENDING_NAMES_SHOWN: usize = 10;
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
    let connected = db::connect_read_only(&config.database).await;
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

    let status = match limited(db::status(&pool)).await {
        Ok(status) => status,
        Err(detail) => {
            println!("{}", tr("status-connection-failed", &[("detail", detail)]));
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
    let marks = marks();
    for migration in &status.applied {
        let (id, mark) = if migration.success {
            ("status-migration-ok", marks.good)
        } else {
            ("status-migration-failed", marks.bad)
        };
        println!(
            "{}",
            tr(
                id,
                &[
                    ("mark", mark.to_string()),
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
                        ("mark", marks.neutral.to_string()),
                        ("version", format!("{:04}", migration.version)),
                        ("description", migration.description.clone()),
                    ]
                )
            );
        }
        println!("{}", t("status-migrations-hint"));
        return overview::show(&pool, true).await;
    }

    let state = limited(settings::get_text(&pool, settings::SITE_STATE))
        .await
        .map_err(Exit::Failed)?;
    println!();
    println!(
        "{}",
        tr(
            "status-site-state",
            &[("value", site_state(state.as_deref()))]
        )
    );
    let timezone = limited(settings::get_text(&pool, settings::SITE_TIMEZONE))
        .await
        .map_err(Exit::Failed)?
        .unwrap_or_else(|| t("value-none"));
    if limited(settings::timezone_pending(&pool))
        .await
        .map_err(Exit::Failed)?
    {
        println!("{}", tr("status-timezone-pending", &[("value", timezone)]));
    } else {
        println!("{}", tr("status-timezone", &[("value", timezone)]));
    }

    accounts(&pool).await?;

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
    let unreadable = limited(two_factor::unreadable_seeds(&pool, key.as_ref()))
        .await
        .map_err(Exit::Failed)?;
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
    overview::show(&pool, false).await
}

async fn limited<T>(query: impl Future<Output = sqlx::Result<T>>) -> Result<T, String> {
    match timeout(LIMIT, query).await {
        Ok(result) => result.map_err(|err| query_error(&err)),
        Err(_) => Err(t("db-error-timeout")),
    }
}

pub fn warning(message: String) -> String {
    tr("warning-line", &[("message", message)])
}

async fn accounts(pool: &PgPool) -> Result<(), Exit> {
    let accounts = limited(mfa::required_accounts(pool, OffsetDateTime::now_utc()))
        .await
        .map_err(Exit::Failed)?;
    println!();
    for line in account_lines(&accounts) {
        println!("{line}");
    }
    Ok(())
}

fn account_lines(accounts: &[RequiredAccount]) -> Vec<String> {
    let mut lines = Vec::new();
    let super_admins: Vec<&RequiredAccount> = accounts
        .iter()
        .filter(|account| account.super_admin)
        .collect();
    if super_admins.is_empty() {
        lines.push(t("status-super-admins-none"));
        lines.push(warning(t("status-no-super-admin")));
    } else {
        lines.push(tr(
            "status-super-admins",
            &[("count", super_admins.len().to_string())],
        ));
        lines.extend(super_admins.iter().map(|account| account_line(account)));
    }

    let pending: Vec<&RequiredAccount> = accounts
        .iter()
        .filter(|account| !account.super_admin && account.state != State::Enabled)
        .collect();
    if !pending.is_empty() {
        lines.push(t("status-pending-accounts"));
        lines.extend(
            pending
                .iter()
                .take(PENDING_NAMES_SHOWN)
                .map(|account| account_line(account)),
        );
        let hidden = pending.len().saturating_sub(PENDING_NAMES_SHOWN);
        if hidden > 0 {
            lines.push(tr("status-pending-more", &[("count", hidden.to_string())]));
        }
    }

    let summary = mfa::summary(accounts);
    if summary.required == 0 {
        lines.push(t("status-two-factor-none-required"));
    } else {
        lines.push(tr_count(
            "status-two-factor-summary",
            count(summary.required),
            &[
                ("enabled", summary.enabled.to_string()),
                ("grace", summary.grace.to_string()),
                ("overdue", summary.overdue.to_string()),
            ],
        ));
    }
    if summary.overdue > 0 {
        lines.push(warning(tr_count(
            "status-two-factor-overdue",
            count(summary.overdue),
            &[],
        )));
    }
    lines
}

fn account_line(account: &RequiredAccount) -> String {
    let who = match &account.email {
        Some(email) => tr(
            "status-account",
            &[
                ("name", account.display_name.clone()),
                ("email", email.clone()),
            ],
        ),
        None => account.display_name.clone(),
    };
    let marks = marks();
    let args = |mark: &str| [("mark", mark.to_string()), ("account", who.clone())];
    match account.state {
        State::Enabled => tr("status-account-enabled", &args(marks.good)),
        State::Grace { days_left } => tr_count(
            "status-account-grace",
            i64::from(days_left),
            &args(marks.neutral),
        ),
        State::Overdue => tr("status-account-overdue", &args(marks.bad)),
        State::NotRequired => who,
    }
}

pub fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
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
        Ok(Some(access)) => open_message(path, &access)?,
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

fn open_message(path: &Path, access: &FileAccess) -> Option<String> {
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
            let command = icacls_command(&path, readers, user);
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
    use std::fmt::Write as _;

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
    let _ = write!(
        command,
        " /grant:r \"{user}:F\" \"*{SYSTEM_SID}:F\" \"*{ADMINISTRATORS_SID}:F\""
    );
    command
}

fn site_state(state: Option<&str>) -> String {
    match state {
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
    use sqlx::types::Uuid;

    use super::*;

    fn account(name: &str, super_admin: bool, state: State) -> RequiredAccount {
        RequiredAccount {
            user_id: Uuid::nil(),
            display_name: name.to_string(),
            email: Some(format!("{}@uce.edu.ec", name.to_lowercase())),
            super_admin,
            state,
        }
    }

    #[test]
    fn the_account_lines_list_super_admins_and_at_most_ten_pending_accounts() {
        let mut accounts = vec![
            account("Ana", true, State::Enabled),
            account("Luis", true, State::Grace { days_left: 1 }),
            account("Rosa", false, State::Enabled),
        ];
        accounts.extend((1..=12).map(|n| account(&format!("Persona{n}"), false, State::Overdue)));

        let lines = account_lines(&accounts);

        assert_eq!(lines.len(), 17, "{lines:#?}");
        assert_eq!(lines[0], "Super administradores activos: 2");
        assert_eq!(
            lines[1],
            "  + Ana (ana@uce.edu.ec): verificación en dos pasos activa"
        );
        assert_eq!(
            lines[2],
            "  - Luis (luis@uce.edu.ec): en días de gracia, le queda 1 día"
        );
        assert_eq!(
            lines[3],
            "Otras cuentas que deben activar la verificación en dos pasos:"
        );
        assert_eq!(
            lines[4],
            "  x Persona1 (persona1@uce.edu.ec): sin verificación en dos pasos y con los días de gracia vencidos"
        );
        assert!(lines[13].contains("Persona10"), "{lines:#?}");
        assert_eq!(lines[14], "  y 2 más");
        assert!(
            !lines.iter().any(|line| line.contains("Rosa")),
            "{lines:#?}"
        );
        assert_eq!(
            lines[15],
            "Verificación en dos pasos obligatoria: 2 de 15 cuentas la tienen, 1 en días de gracia y 12 con los días de gracia vencidos"
        );
        assert!(
            lines[16].starts_with("Aviso: 12 cuentas pasaron sus días de gracia"),
            "{lines:#?}"
        );
    }

    #[test]
    fn without_super_admins_the_account_lines_ask_for_admin_create() {
        assert_eq!(
            account_lines(&[]),
            vec![
                "Super administradores activos: ninguno",
                "Aviso: no hay ningún super administrador activo. Ejecuta `ateneo admin create`.",
                "Verificación en dos pasos obligatoria: ninguna cuenta la necesita",
            ]
        );
    }

    #[tokio::test]
    async fn a_query_without_an_answer_ends_with_a_clear_message() {
        let query = std::future::pending::<sqlx::Result<()>>();

        let found = timeout(4 * LIMIT, limited(query)).await.expect("it hung");

        assert_eq!(found, Err("PostgreSQL no respondió a tiempo.".to_string()));
    }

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
            open_message(Path::new("ateneo.toml"), &FileAccess::Private),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_message_names_the_readers_and_quotes_the_real_user() {
        let message = open_message(
            Path::new(r"C:\Ateneo\ateneo.toml"),
            &FileAccess::Open {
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
            &FileAccess::Open {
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
            &FileAccess::Open { mode: 0o644 },
        )
        .unwrap();

        assert!(message.contains("644"), "{message}");
        assert!(
            message.contains(r#"chmod 600 "/etc/ateneo/ateneo.toml""#),
            "{message}"
        );
    }
}
