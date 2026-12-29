// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

mod batches;
pub mod detect;
mod inspect;
mod query;
mod status;

use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use sqlx::migrate::{MigrateError, Migrator};
use sqlx::postgres::{PgConnectOptions, PgConnection, PgPool, PgPoolOptions};
use sqlx::{ConnectOptions, Connection, Executor};

use crate::config::{DatabaseConfig, DatabaseParts};

pub use batches::BATCH;
pub(crate) use batches::delete_in_batches;
pub use inspect::{Incompatible, Inspection, MIN_SERVER_MAJOR, MIN_SERVER_VERSION, inspect};
pub use query::{QueryProblem, within};
pub use status::{AppliedMigration, PendingMigration, Status, status};

pub static MIGRATOR: Migrator = sqlx::migrate!();

const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);
const RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(100), Duration::from_millis(300)];
const READ_ONLY_SQL: &str = "SET default_transaction_read_only = on; SET statement_timeout = '5s'";

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("no se pudo conectar a PostgreSQL: {0}")]
    Connect(#[source] sqlx::Error),

    #[error("PostgreSQL no respondió a tiempo")]
    ConnectTimeout,

    #[error("no se pudieron aplicar las migraciones: {0}")]
    Migrate(#[from] MigrateError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectProblem {
    BadCredentials,
    PeerAuthentication,
    NoServer,
    ConnectionLost,
    DatabaseMissing,
    Timeout,
    Other,
}

impl DbError {
    pub fn problem(&self) -> Option<ConnectProblem> {
        match self {
            Self::Connect(err) => Some(connect_problem(err)),
            Self::ConnectTimeout => Some(ConnectProblem::Timeout),
            Self::Migrate(_) => None,
        }
    }
}

pub fn connect_problem(err: &sqlx::Error) -> ConnectProblem {
    match err {
        sqlx::Error::Database(db) => server_problem(db.code().as_deref(), db.message()),
        sqlx::Error::PoolTimedOut => ConnectProblem::Timeout,
        sqlx::Error::Io(io) => io_problem(io.kind()),
        _ => ConnectProblem::Other,
    }
}

fn io_problem(kind: io::ErrorKind) -> ConnectProblem {
    match kind {
        io::ErrorKind::TimedOut => ConnectProblem::Timeout,
        io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::UnexpectedEof
        | io::ErrorKind::BrokenPipe => ConnectProblem::ConnectionLost,
        _ => ConnectProblem::NoServer,
    }
}

pub fn server_problem(code: Option<&str>, message: &str) -> ConnectProblem {
    match code {
        Some("28000") if unquoted(message).to_lowercase().contains("peer") => {
            ConnectProblem::PeerAuthentication
        }
        Some("28P01" | "28000") => ConnectProblem::BadCredentials,
        Some("3D000") => ConnectProblem::DatabaseMissing,
        _ => ConnectProblem::Other,
    }
}

fn unquoted(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut closing: Option<char> = None;
    for c in message.chars() {
        match closing {
            Some(end) if c == end => closing = None,
            Some(_) => {}
            None => match c {
                '"' => closing = Some('"'),
                '«' => closing = Some('»'),
                '“' => closing = Some('”'),
                _ => out.push(c),
            },
        }
    }
    out
}

fn options(url: &str) -> Result<PgConnectOptions, DbError> {
    let options: PgConnectOptions = url.parse().map_err(DbError::Connect)?;
    Ok(options.disable_statement_logging())
}

fn worth_another_try(err: &DbError) -> bool {
    err.problem() == Some(ConnectProblem::ConnectionLost)
}

async fn with_retries<T, F, Fut>(mut attempt: F) -> Result<T, DbError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, DbError>>,
{
    let mut delays = RETRY_DELAYS.iter();
    loop {
        match attempt().await {
            Err(err) if worth_another_try(&err) => match delays.next() {
                Some(delay) => tokio::time::sleep(*delay).await,
                None => return Err(err),
            },
            result => return result,
        }
    }
}

pub(crate) async fn connect_once(options: &PgConnectOptions) -> Result<PgConnection, DbError> {
    with_retries(|| try_connect(options)).await
}

async fn try_connect(options: &PgConnectOptions) -> Result<PgConnection, DbError> {
    match tokio::time::timeout(ACQUIRE_TIMEOUT, PgConnection::connect_with(options)).await {
        Err(_) => Err(DbError::ConnectTimeout),
        Ok(Err(err)) => Err(DbError::Connect(err)),
        Ok(Ok(connection)) => Ok(connection),
    }
}

pub async fn connect(config: &DatabaseConfig) -> Result<PgPool, DbError> {
    connect_pool(config, PgPoolOptions::new()).await
}

pub async fn connect_read_only(config: &DatabaseConfig) -> Result<PgPool, DbError> {
    let pool = PgPoolOptions::new().after_connect(|connection, _| {
        Box::pin(async move {
            connection.execute(READ_ONLY_SQL).await?;
            Ok(())
        })
    });
    connect_pool(config, pool).await
}

async fn connect_pool(config: &DatabaseConfig, pool: PgPoolOptions) -> Result<PgPool, DbError> {
    let options = options(&config.url)?;
    let _ = connect_once(&options).await?.close().await;

    pool.max_connections(config.max_connections)
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .connect_with(options)
        .await
        .map_err(DbError::Connect)
}

pub fn uses_localhost(url: &str) -> bool {
    url.parse::<PgConnectOptions>()
        .is_ok_and(|options| detect::is_localhost(options.get_host()))
}

pub async fn list_databases(parts: &DatabaseParts) -> Result<Vec<String>, DbError> {
    let mut connection = connect_once(&options(&parts.to_url())?).await?;
    let names = sqlx::query_scalar(
        "SELECT datname FROM pg_database \
         WHERE datname NOT IN ('template0', 'template1') \
         AND datallowconn \
         AND has_database_privilege(current_user, datname, 'CONNECT') \
         ORDER BY datname",
    )
    .fetch_all(&mut connection)
    .await
    .map_err(DbError::Connect);
    let _ = connection.close().await;
    names
}

pub async fn migrate(pool: &PgPool) -> Result<(), DbError> {
    MIGRATOR.run(pool).await?;
    Ok(())
}

pub fn is_listening(host: &str, port: u16, timeout: Duration) -> bool {
    let Ok(addresses) = (host, port).to_socket_addrs() else {
        return false;
    };
    addresses
        .collect::<Vec<SocketAddr>>()
        .iter()
        .any(|address| TcpStream::connect_timeout(address, timeout).is_ok())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn io_error(kind: io::ErrorKind) -> DbError {
        DbError::Connect(sqlx::Error::Io(io::Error::from(kind)))
    }

    async fn attempts(results: &[Option<io::ErrorKind>]) -> (usize, Result<(), DbError>) {
        let count = Cell::new(0);
        let result = with_retries(|| {
            let index = count.get();
            count.set(index + 1);
            std::future::ready(match results.get(index).copied().flatten() {
                Some(kind) => Err(io_error(kind)),
                None => Ok(()),
            })
        })
        .await;
        (count.get(), result)
    }

    fn problem_of(result: &Result<(), DbError>) -> Option<ConnectProblem> {
        result.as_ref().err().and_then(DbError::problem)
    }

    #[test]
    fn retries_only_when_the_connection_was_cut() {
        assert!(worth_another_try(&io_error(io::ErrorKind::ConnectionReset)));
        assert!(worth_another_try(&io_error(io::ErrorKind::UnexpectedEof)));
        assert!(!worth_another_try(&io_error(
            io::ErrorKind::ConnectionRefused
        )));
        assert!(!worth_another_try(&io_error(io::ErrorKind::TimedOut)));
        assert!(!worth_another_try(&DbError::ConnectTimeout));
    }

    #[tokio::test]
    async fn a_connection_cut_three_times_is_reported_as_lost() {
        let reset = Some(io::ErrorKind::ConnectionReset);

        let (count, result) = attempts(&[reset, reset, reset, None]).await;

        assert_eq!(count, 3);
        assert_eq!(problem_of(&result), Some(ConnectProblem::ConnectionLost));
    }

    #[tokio::test]
    async fn another_error_after_a_cut_stops_the_retries() {
        let reset = Some(io::ErrorKind::ConnectionReset);
        let refused = Some(io::ErrorKind::ConnectionRefused);

        let (count, result) = attempts(&[reset, reset, refused]).await;
        assert_eq!(count, 3);
        assert_eq!(problem_of(&result), Some(ConnectProblem::NoServer));

        let (count, result) = attempts(&[reset, refused]).await;
        assert_eq!(count, 2);
        assert_eq!(problem_of(&result), Some(ConnectProblem::NoServer));
    }

    #[tokio::test]
    async fn other_errors_are_tried_only_once() {
        for (kind, problem) in [
            (io::ErrorKind::ConnectionRefused, ConnectProblem::NoServer),
            (io::ErrorKind::TimedOut, ConnectProblem::Timeout),
        ] {
            let (count, result) = attempts(&[Some(kind), None]).await;

            assert_eq!(count, 1, "{kind:?}");
            assert_eq!(problem_of(&result), Some(problem), "{kind:?}");
        }
    }

    #[tokio::test]
    async fn a_connection_after_a_cut_succeeds() {
        let (count, result) = attempts(&[Some(io::ErrorKind::ConnectionReset), None]).await;

        assert_eq!(count, 2);
        assert!(result.is_ok());
    }
}
