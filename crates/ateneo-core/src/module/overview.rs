// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Duration;

use sqlx::PgPool;
use sqlx::types::time::OffsetDateTime;

use super::{Health, Registry, health};
use crate::db::{QueryProblem, within};
use crate::jobs::{self, Summary};

const STORED_SQL: &str = "SELECT module_id, enabled FROM modules ORDER BY module_id";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    pub queue: Result<Summary, QueryProblem>,
    pub modules: Result<Modules, QueryProblem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Modules {
    pub known: Vec<Known>,
    pub unknown: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub id: &'static str,
    pub name: &'static str,
    pub state: State,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Off,
    Waiting(Vec<&'static str>),
    On(Health),
}

impl Registry {
    pub async fn overview(&self, pool: &PgPool, now: OffsetDateTime, limit: Duration) -> Overview {
        let stored: Result<Vec<(String, bool)>, QueryProblem> =
            within(limit, sqlx::query_as(STORED_SQL).fetch_all(pool)).await;
        let on: Vec<String> = stored
            .iter()
            .flatten()
            .filter(|(_, enabled)| *enabled)
            .map(|(id, _)| id.clone())
            .collect();
        let working = self.working(&on);
        let checked = self
            .modules()
            .iter()
            .filter(|module| working.contains(&module.id));
        let (queue, reports) = tokio::join!(
            within(limit, jobs::summary(pool, &working, now)),
            health::check(checked, pool, limit)
        );

        let state = |id: &'static str| {
            if let Some(report) = reports.iter().find(|report| report.module == id) {
                return State::On(report.health);
            }
            if !on.iter().any(|other| other == id) {
                return State::Off;
            }
            let mut missing = self.needs(id);
            missing.retain(|needed| !working.contains(needed));
            State::Waiting(missing)
        };
        let modules = stored.map(|stored| Modules {
            known: self
                .modules()
                .iter()
                .map(|module| Known {
                    id: module.id,
                    name: module.info.name,
                    state: state(module.id),
                })
                .collect(),
            unknown: stored
                .into_iter()
                .map(|(id, _)| id)
                .filter(|id| self.get(id).is_none())
                .collect(),
        });
        Overview { queue, modules }
    }
}
