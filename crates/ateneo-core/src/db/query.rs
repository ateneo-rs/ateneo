// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Duration;

use tokio::time::timeout;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryProblem {
    MissingTable,
    Timeout,
    DatabaseError,
}

impl QueryProblem {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingTable => "missing_table",
            Self::Timeout => "timeout",
            Self::DatabaseError => "database_error",
        }
    }

    pub fn of(err: &sqlx::Error) -> Self {
        match err {
            sqlx::Error::PoolTimedOut => Self::Timeout,
            sqlx::Error::Database(database) => match database.code().as_deref() {
                Some("42P01") => Self::MissingTable,
                Some("57014") => Self::Timeout,
                _ => Self::DatabaseError,
            },
            _ => Self::DatabaseError,
        }
    }
}

pub async fn within<T>(
    limit: Duration,
    query: impl Future<Output = sqlx::Result<T>>,
) -> Result<T, QueryProblem> {
    match timeout(limit, query).await {
        Ok(result) => result.map_err(|err| QueryProblem::of(&err)),
        Err(_) => Err(QueryProblem::Timeout),
    }
}
