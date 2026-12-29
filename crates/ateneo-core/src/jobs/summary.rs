// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use sqlx::PgExecutor;
use sqlx::types::time::OffsetDateTime;

use super::LOCK_TIMEOUT;

const SUMMARY_SQL: &str = "SELECT state, kind, count(*), min(since), max(since) FROM ( \
         SELECT CASE \
                 WHEN status = 'running' AND locked_at <= $3 THEN 'stuck' \
                 WHEN status <> 'queued' THEN status \
                 WHEN split_part(kind, '.', 1) = 'module' \
                     AND split_part(kind, '.', 2) <> ALL($1) THEN 'paused' \
                 WHEN run_at <= $2 THEN 'ready' \
                 ELSE 'scheduled' \
             END AS state, \
             CASE WHEN status = 'failed' THEN kind END AS kind, \
             coalesce(finished_at, locked_at, run_at) AS since \
         FROM jobs \
     ) AS job \
     GROUP BY state, kind \
     ORDER BY max(since) DESC, kind";

type Row = (String, Option<String>, i64, OffsetDateTime, OffsetDateTime);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub ready: i64,
    pub scheduled: i64,
    pub paused: i64,
    pub running: i64,
    pub stuck: i64,
    pub done: i64,
    pub failed: i64,
    pub ready_since: Option<OffsetDateTime>,
    pub stuck_since: Option<OffsetDateTime>,
    pub failures: Vec<Failures>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failures {
    pub kind: String,
    pub count: i64,
    pub last: OffsetDateTime,
}

pub async fn summary<'e>(
    executor: impl PgExecutor<'e>,
    working: &[&str],
    now: OffsetDateTime,
) -> sqlx::Result<Summary> {
    let rows: Vec<Row> = sqlx::query_as(SUMMARY_SQL)
        .bind(working)
        .bind(now)
        .bind(now - LOCK_TIMEOUT)
        .fetch_all(executor)
        .await?;
    let mut summary = Summary::default();
    for (state, kind, count, first, last) in rows {
        match (state.as_str(), kind) {
            ("ready", _) => {
                summary.ready = count;
                summary.ready_since = Some(first);
            }
            ("scheduled", _) => summary.scheduled = count,
            ("paused", _) => summary.paused = count,
            ("running", _) => summary.running = count,
            ("stuck", _) => {
                summary.stuck = count;
                summary.stuck_since = Some(first);
            }
            ("done", _) => summary.done = count,
            (_, Some(kind)) => {
                summary.failed += count;
                summary.failures.push(Failures { kind, count, last });
            }
            (_, None) => {}
        }
    }
    Ok(summary)
}
