// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;

use ateneo_core::config::{self, NewConfig};
use ateneo_core::db;
use ateneo_core::install::{self, DatabaseSource, Install, Saved};
use sqlx::PgPool;
use sqlx::types::time::OffsetDateTime;

use super::site::language_name;
use super::{Answers, Database};
use crate::admin;
use crate::exit::{Exit, Prompt, config_error, db_error, query_error};
use crate::i18n::{t, tr};
use crate::modules;
use crate::prompt;

pub(super) fn summary(answers: &Answers, path: &Path) -> String {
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

pub(super) async fn finish(pool: &PgPool, answers: &Answers, path: &Path) -> Result<(), Exit> {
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
        &modules::registry(),
        OffsetDateTime::now_utc(),
    )
    .await
}

fn failed() -> Result<(), Exit> {
    cliclack::outro_cancel(t("init-failed")).or_cancel()?;
    Err(Exit::Reported)
}
