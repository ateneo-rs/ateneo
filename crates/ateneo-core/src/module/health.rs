// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::sync::Arc;
use std::time::Duration;
use std::{io, thread};

use sqlx::PgPool;
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout_at};

use super::{Module, Registered, is_code};
use crate::jobs::{NO_THREAD, PANIC};

pub const LIMIT: Duration = Duration::from_secs(5);
pub const TIMEOUT: &str = "timeout";
pub const INVALID_CODE: &str = "invalid_code";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Good,
    Warning(&'static str),
    Failing(&'static str),
}

impl Health {
    fn checked(self) -> Self {
        match self {
            Self::Warning(code) if !is_code(code) => Self::Warning(INVALID_CODE),
            Self::Failing(code) if !is_code(code) => Self::Failing(INVALID_CODE),
            valid => valid,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub module: &'static str,
    pub health: Health,
}

pub async fn check<'a>(
    modules: impl IntoIterator<Item = &'a Registered>,
    pool: &PgPool,
    limit: Duration,
) -> Vec<Report> {
    let deadline = Instant::now() + limit;
    let started: Vec<_> = modules
        .into_iter()
        .map(|registered| {
            let running = launch(Arc::clone(&registered.module), pool.clone());
            (registered.id, running)
        })
        .collect();

    let mut reports = Vec::with_capacity(started.len());
    for (module, running) in started {
        let health = match running {
            Ok((cancel, result)) => {
                let result = timeout_at(deadline, result).await;
                drop(cancel);
                match result {
                    Ok(Ok(health)) => health.checked(),
                    Ok(Err(_)) => Health::Failing(PANIC),
                    Err(_) => Health::Failing(TIMEOUT),
                }
            }
            Err(_) => Health::Failing(NO_THREAD),
        };
        reports.push(Report { module, health });
    }
    reports
}

fn launch(
    module: Arc<dyn Module>,
    pool: PgPool,
) -> io::Result<(oneshot::Sender<()>, oneshot::Receiver<Health>)> {
    let (cancel, cancelled) = oneshot::channel();
    let (report, result) = oneshot::channel();
    let runtime = Handle::current();
    thread::Builder::new()
        .name("ateneo-health".into())
        .spawn(move || {
            let health = runtime.block_on(async {
                tokio::select! {
                    biased;
                    _ = cancelled => None,
                    health = async { module.health(&pool).await } => Some(health),
                }
            });
            if let Some(health) = health {
                let _ = report.send(health);
            }
        })?;
    Ok((cancel, result))
}
