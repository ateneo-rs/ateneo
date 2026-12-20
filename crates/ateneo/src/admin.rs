// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use ateneo_core::auth::admin::{self, Account, Invalid, NewAdmin, Outcome};
use ateneo_core::auth::context::Kind;
use ateneo_core::auth::mfa;
use ateneo_core::auth::policy::{self, Problem};
use ateneo_core::config::{self, Config};
use ateneo_core::{db, settings};
use sqlx::types::time::OffsetDateTime;

use crate::exit::{Exit, Prompt, db_error, detailed, hash_error};
use crate::i18n::{t, tr, tr_count};
use crate::prompt;
use crate::terminal::{self, is_interactive};

pub const ENV_NAME: &str = "ATENEO_ADMIN_NAME";
pub const ENV_EMAIL: &str = "ATENEO_ADMIN_EMAIL";
pub const ENV_PASSWORD_FILE: &str = "ATENEO_ADMIN_PASSWORD_FILE";
pub const ENV_PASSWORD: &str = "ATENEO_ADMIN_PASSWORD";
pub const PASSWORD_FILE_MAX_BYTES: u64 = 4096;

pub struct Variables {
    name: String,
    email: String,
    password_file: PathBuf,
}

pub enum FromEnv {
    Unset,
    Missing(Vec<&'static str>),
    Set(Variables),
}

#[derive(Debug)]
enum FileProblem {
    NotFound,
    Read(io::Error),
    Empty,
    NotText,
    TooLarge,
}

pub async fn create() -> Result<(), Exit> {
    refuse_password_variable(env_var)?;
    let path = config::path();
    if !path.exists() {
        return Err(Exit::Failed(tr(
            "config-missing-file",
            &[("path", path.display().to_string())],
        )));
    }
    let loaded = Config::load()?;
    let prepared = if is_interactive() {
        None
    } else {
        Some(account_from_env(&loaded.domain).await?)
    };
    cliclack::intro(t("admin-create-intro")).or_cancel()?;
    match create_in(&loaded, prepared).await {
        Err(Exit::Failed(message)) => {
            cliclack::outro_cancel(message).or_cancel()?;
            Err(Exit::Reported)
        }
        other => other,
    }
}

async fn account_from_env(domain: &str) -> Result<Account, Exit> {
    let missing = match from_env(env_var) {
        FromEnv::Set(variables) => return from_variables(&variables, domain).await,
        FromEnv::Unset => vec![ENV_NAME, ENV_EMAIL, ENV_PASSWORD_FILE],
        FromEnv::Missing(missing) => missing,
    };
    Err(Exit::Failed(terminal::with_reason(
        "admin create",
        tr(
            "admin-create-auto-missing",
            &[("variables", missing.join(", "))],
        ),
    )))
}

async fn create_in(loaded: &Config, prepared: Option<Account>) -> Result<(), Exit> {
    let spinner = prompt::spinner(&t("admin-create-connecting"));
    let pool = match db::connect(&loaded.database).await {
        Ok(pool) => {
            spinner.clear();
            pool
        }
        Err(err) => {
            spinner.clear();
            return Err(Exit::Failed(db_error(&err)));
        }
    };
    if settings::get_text(&pool, settings::SITE_STATE)
        .await?
        .is_none()
    {
        return Err(Exit::Failed(t("admin-create-not-installed")));
    }
    let others = admin::active_super_admins(&pool).await?;
    if others > 0 {
        cliclack::log::warning(tr_count("admin-create-others", others, &[])).or_cancel()?;
    }
    let account = match prepared {
        Some(account) => account,
        None => {
            let account = ask(&loaded.domain).await?;
            cliclack::note(t("admin-create-summary-title"), summary(&account)).or_cancel()?;
            if !prompt::yes_no(&t("admin-create-confirm"), false)? {
                cliclack::outro_cancel(t("admin-create-not-confirmed")).or_cancel()?;
                return Err(Exit::Cancelled);
            }
            account
        }
    };
    match admin::create_super_admin(&pool, &account, OffsetDateTime::now_utc()).await? {
        Outcome::Created { .. } => {
            let done = tr(
                "admin-create-done",
                &[("email", account.email().to_string())],
            );
            cliclack::outro(format!("{done} {}", done_reminder())).or_cancel()?;
            Ok(())
        }
        Outcome::EmailTaken => Err(Exit::Failed(t("admin-create-email-taken"))),
        Outcome::NotInstalled => Err(Exit::Failed(t("admin-create-not-installed"))),
    }
}

fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

pub fn refuse_password_variable(env: impl Fn(&str) -> Option<String>) -> Result<(), Exit> {
    match config::env_value(env, ENV_PASSWORD) {
        Some(_) => Err(Exit::Failed(t("admin-password-variable"))),
        None => Ok(()),
    }
}

pub fn from_env(env: impl Fn(&str) -> Option<String>) -> FromEnv {
    let name = config::env_value(&env, ENV_NAME);
    let email = config::env_value(&env, ENV_EMAIL);
    let file = config::env_value(&env, ENV_PASSWORD_FILE);
    match (name, email, file) {
        (Some(name), Some(email), Some(file)) => FromEnv::Set(Variables {
            name,
            email,
            password_file: PathBuf::from(file),
        }),
        (None, None, None) => FromEnv::Unset,
        (name, email, file) => FromEnv::Missing(
            [
                (ENV_NAME, name.is_none()),
                (ENV_EMAIL, email.is_none()),
                (ENV_PASSWORD_FILE, file.is_none()),
            ]
            .into_iter()
            .filter(|(_, missing)| *missing)
            .map(|(variable, _)| variable)
            .collect(),
        ),
    }
}

pub async fn from_variables(variables: &Variables, domain: &str) -> Result<Account, Exit> {
    let password = read_password_file(&variables.password_file)?;
    let new = NewAdmin {
        display_name: &variables.name,
        email: &variables.email,
        password: &password,
    };
    match admin::prepare(&new, domain).await {
        Ok(Ok(account)) => Ok(account),
        Ok(Err(invalid)) => Err(Exit::Failed(variable_message(invalid))),
        Err(err) => Err(Exit::Failed(hash_error(&err))),
    }
}

pub async fn ask(domain: &str) -> Result<Account, Exit> {
    let name = prompt::text(&t("admin-name"), &t("admin-name-example"), None, |value| {
        admin::clean_name(value).ok_or_else(|| t("admin-name-invalid"))
    })?;
    let email = prompt::text(
        &t("admin-email"),
        &t("admin-email-example"),
        None,
        |value| admin::clean_email(value).ok_or_else(|| t("admin-email-invalid")),
    )?;
    loop {
        let password = prompt::password(&tr(
            "admin-password",
            &[("min", policy::MIN_LENGTH.to_string())],
        ))?;
        if let Err(problem) = policy::check(&password, &admin::context(domain, &name, &email)) {
            cliclack::log::error(problem_message(problem)).or_cancel()?;
            continue;
        }
        let again = prompt::password(&t("admin-password-again"))?;
        if again != password {
            cliclack::log::error(t("admin-password-mismatch")).or_cancel()?;
            continue;
        }
        let new = NewAdmin {
            display_name: &name,
            email: &email,
            password: &password,
        };
        return match admin::prepare(&new, domain).await {
            Ok(Ok(account)) => Ok(account),
            Ok(Err(invalid)) => Err(Exit::Failed(invalid_message(invalid))),
            Err(err) => Err(Exit::Failed(hash_error(&err))),
        };
    }
}

pub fn summary(account: &Account) -> String {
    tr(
        "admin-summary",
        &[
            ("name", account.display_name().to_string()),
            ("email", account.email().to_string()),
        ],
    )
}

pub fn done_reminder() -> String {
    tr(
        "admin-two-step-reminder",
        &[("days", mfa::GRACE_DAYS.to_string())],
    )
}

pub fn problem_message(problem: Problem) -> String {
    match problem {
        Problem::TooShort => tr(
            "admin-password-too-short",
            &[("min", policy::MIN_LENGTH.to_string())],
        ),
        Problem::TooLong => tr(
            "admin-password-too-long",
            &[("max", policy::MAX_LENGTH.to_string())],
        ),
        Problem::Common => t("admin-password-common"),
        Problem::ContainsContextWord(Kind::Name | Kind::Email) => t("admin-password-personal"),
        Problem::ContainsContextWord(Kind::Ateneo | Kind::Institution | Kind::Domain) => {
            t("admin-password-site")
        }
    }
}

fn invalid_message(invalid: Invalid) -> String {
    match invalid {
        Invalid::Name => t("admin-name-invalid"),
        Invalid::Email => t("admin-email-invalid"),
        Invalid::Password(problem) => problem_message(problem),
    }
}

fn variable_message(invalid: Invalid) -> String {
    let variable = match invalid {
        Invalid::Name => ENV_NAME,
        Invalid::Email => ENV_EMAIL,
        Invalid::Password(_) => ENV_PASSWORD_FILE,
    };
    tr(
        "admin-variable-invalid",
        &[
            ("variable", variable.to_string()),
            ("reason", invalid_message(invalid)),
        ],
    )
}

fn read_password_file(path: &Path) -> Result<String, Exit> {
    let shown = [
        ("variable", ENV_PASSWORD_FILE.to_string()),
        ("path", path.display().to_string()),
    ];
    read_limited(path).map_err(|problem| {
        Exit::Failed(match problem {
            FileProblem::NotFound => tr("admin-password-file-missing", &shown),
            FileProblem::Read(err) => detailed(tr("admin-password-file-read", &shown), &err),
            FileProblem::Empty => tr("admin-password-file-empty", &shown),
            FileProblem::NotText => tr("admin-password-file-not-text", &shown),
            FileProblem::TooLarge => tr(
                "admin-password-file-too-large",
                &[
                    ("variable", ENV_PASSWORD_FILE.to_string()),
                    ("path", path.display().to_string()),
                    ("kib", (PASSWORD_FILE_MAX_BYTES / 1024).to_string()),
                    ("max", policy::MAX_LENGTH.to_string()),
                ],
            ),
        })
    })
}

fn read_limited(path: &Path) -> Result<String, FileProblem> {
    let file = File::open(path).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => FileProblem::NotFound,
        _ => FileProblem::Read(err),
    })?;
    let mut bytes = Vec::new();
    file.take(PASSWORD_FILE_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(FileProblem::Read)?;
    if !u64::try_from(bytes.len()).is_ok_and(|length| length <= PASSWORD_FILE_MAX_BYTES) {
        return Err(FileProblem::TooLarge);
    }
    let text = String::from_utf8(bytes).map_err(|_| FileProblem::NotText)?;
    let password = without_final_newline(&text);
    if password.is_empty() {
        return Err(FileProblem::Empty);
    }
    Ok(password.to_string())
}

fn without_final_newline(text: &str) -> &str {
    text.strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn env(vars: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    }

    fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("ateneo-admin-unit-{}-{name}", std::process::id()));
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn only_one_final_newline_is_removed() {
        assert_eq!(without_final_newline("clave\n"), "clave");
        assert_eq!(without_final_newline("clave\r\n"), "clave");
        assert_eq!(without_final_newline("clave\n\n"), "clave\n");
        assert_eq!(without_final_newline(" clave "), " clave ");
        assert_eq!(without_final_newline("clave\r"), "clave\r");
        assert_eq!(without_final_newline("\n"), "");
    }

    #[test]
    fn the_three_variables_go_together() {
        assert!(matches!(from_env(env(&[])), FromEnv::Unset));
        assert!(matches!(
            from_env(env(&[(ENV_NAME, " "), (ENV_EMAIL, "")])),
            FromEnv::Unset
        ));
        let FromEnv::Missing(missing) = from_env(env(&[(ENV_NAME, "Ana Pérez")])) else {
            panic!("expected the missing variables");
        };
        assert_eq!(missing, [ENV_EMAIL, ENV_PASSWORD_FILE]);
        let FromEnv::Set(variables) = from_env(env(&[
            (ENV_NAME, "Ana Pérez"),
            (ENV_EMAIL, "admin@demo.edu.ec"),
            (ENV_PASSWORD_FILE, "/run/secrets/admin"),
        ])) else {
            panic!("expected the three variables");
        };
        assert_eq!(variables.name, "Ana Pérez");
        assert_eq!(variables.password_file, PathBuf::from("/run/secrets/admin"));
    }

    #[test]
    fn the_password_variable_is_refused_without_showing_it() {
        assert!(refuse_password_variable(env(&[])).is_ok());
        assert!(refuse_password_variable(env(&[(ENV_PASSWORD, " ")])).is_ok());
        let Err(Exit::Failed(message)) =
            refuse_password_variable(env(&[(ENV_PASSWORD, "valor-que-no-se-muestra")]))
        else {
            panic!("expected a refusal");
        };
        assert!(message.contains(ENV_PASSWORD_FILE), "{message}");
        assert!(!message.contains("valor-que-no-se-muestra"), "{message}");
    }

    #[test]
    fn password_files_keep_spaces_and_lose_one_newline() {
        let path = temp_file("spaces", b" nubes moradas sobre quito \r\n");
        assert_eq!(read_limited(&path).unwrap(), " nubes moradas sobre quito ");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn bad_password_files_are_reported_without_their_contents() {
        let missing = std::env::temp_dir().join("ateneo-admin-unit-no-existe");
        assert!(matches!(read_limited(&missing), Err(FileProblem::NotFound)));

        for (name, bytes) in [("empty", &b""[..]), ("newline", &b"\r\n"[..])] {
            let path = temp_file(name, bytes);
            assert!(
                matches!(read_limited(&path), Err(FileProblem::Empty)),
                "{name}"
            );
            fs::remove_file(path).unwrap();
        }

        let path = temp_file("binary", &[0xff, 0xfe, 0x00]);
        assert!(matches!(read_limited(&path), Err(FileProblem::NotText)));
        fs::remove_file(path).unwrap();

        let big = vec![b'x'; 5000];
        let path = temp_file("big", &big);
        assert!(matches!(read_limited(&path), Err(FileProblem::TooLarge)));
        let Err(Exit::Failed(message)) = read_password_file(&path) else {
            panic!("expected an error");
        };
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(!message.contains("xxxx"), "{message}");
        fs::remove_file(path).unwrap();

        let exact = vec![b'y'; 4096];
        let path = temp_file("exact", &exact);
        assert_eq!(read_limited(&path).unwrap().len(), 4096);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn each_password_problem_has_its_own_message() {
        assert!(problem_message(Problem::TooShort).contains("15"));
        assert!(problem_message(Problem::TooLong).contains("256"));
        assert!(problem_message(Problem::Common).contains("común"));
        assert_eq!(
            problem_message(Problem::ContainsContextWord(Kind::Name)),
            problem_message(Problem::ContainsContextWord(Kind::Email))
        );
        assert_eq!(
            problem_message(Problem::ContainsContextWord(Kind::Domain)),
            problem_message(Problem::ContainsContextWord(Kind::Ateneo))
        );
        assert_ne!(
            problem_message(Problem::ContainsContextWord(Kind::Name)),
            problem_message(Problem::ContainsContextWord(Kind::Domain))
        );
    }

    #[test]
    fn invalid_variables_name_the_variable() {
        assert!(variable_message(Invalid::Name).contains(ENV_NAME));
        assert!(variable_message(Invalid::Email).contains(ENV_EMAIL));
        let password = variable_message(Invalid::Password(Problem::Common));
        assert!(password.contains(ENV_PASSWORD_FILE), "{password}");
        assert!(password.contains("común"), "{password}");
    }
}
