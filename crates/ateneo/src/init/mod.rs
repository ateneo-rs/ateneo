// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

mod automatic;
mod database;
mod finish;
mod server;
mod site;

use ateneo_core::auth::admin::Account;
use ateneo_core::config;

use crate::admin;
use crate::exit::{Exit, Prompt};
use crate::i18n::{t, tr};
use crate::prompt;
use crate::terminal::{self, is_interactive};
use automatic::automatic;
use database::check_database;
use finish::{finish, summary};
use server::connect;
use site::{ask_domain, ask_installer_language, ask_site_language, ask_timezone};

pub use site::language_list;

const DOCKER_MARKER: &str = "/.dockerenv";

enum Database {
    FromEnvironment { docker: bool },
    Typed(String),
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
    terminal::allow_ctrl_c();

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

fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}
