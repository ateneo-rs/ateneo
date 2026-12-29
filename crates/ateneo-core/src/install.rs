// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use serde_json::json;
use sqlx::PgPool;
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;

use crate::audit::{self, Entry};
use crate::auth::admin::{self, Account, Outcome};
use crate::module::{Arrival, Registry};
use crate::settings::{self, SiteState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseSource {
    Docker,
    Environment,
    File,
}

impl DatabaseSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Environment => "environment",
            Self::File => "file",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub domain: String,
    pub database: DatabaseSource,
    pub site_language: String,
    pub timezone: String,
    pub timezone_pending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    Installed,
    WithAdmin { user_id: Uuid },
    EmailTaken,
}

pub async fn save(
    pool: &PgPool,
    install: &Install,
    admin: Option<&Account>,
    modules: &Registry,
    now: OffsetDateTime,
) -> sqlx::Result<Saved> {
    let mut tx = pool.begin().await?;
    let arrival = match settings::get_text(&mut *tx, settings::SITE_STATE).await? {
        None => Arrival::NewInstall,
        Some(_) => Arrival::Update,
    };
    modules.store_new(&mut *tx, arrival, now).await?;
    settings::set(
        &mut *tx,
        settings::SITE_LANGUAGE,
        &json!(install.site_language),
    )
    .await?;
    settings::set(&mut *tx, settings::SITE_TIMEZONE, &json!(install.timezone)).await?;
    if install.timezone_pending {
        settings::set(&mut *tx, settings::SITE_TIMEZONE_PENDING, &json!(true)).await?;
    } else {
        settings::delete(&mut *tx, settings::SITE_TIMEZONE_PENDING).await?;
    }
    settings::set(
        &mut *tx,
        settings::SITE_STATE,
        &json!(SiteState::InstallIncomplete.as_str()),
    )
    .await?;
    audit::record(
        &mut *tx,
        &Entry::console(audit::INSTALL_INIT).details(json!({
            "domain": install.domain,
            "database": install.database.as_str(),
            "site_language": install.site_language,
            "timezone": install.timezone,
            "timezone_pending": install.timezone_pending,
        })),
    )
    .await?;
    let saved = match admin {
        None => Saved::Installed,
        Some(account) => match admin::insert(&mut tx, account, now).await? {
            Outcome::Created { user_id, .. } => Saved::WithAdmin { user_id },
            Outcome::EmailTaken => return Ok(Saved::EmailTaken),
            Outcome::NotInstalled => return Err(sqlx::Error::RowNotFound),
        },
    };
    tx.commit().await?;
    Ok(saved)
}
