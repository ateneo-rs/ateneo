// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::io;
use std::time::Duration;

use ateneo_core::config::{DatabaseConfig, DatabaseParts, redact_url, validate_host};
use ateneo_core::db::{self, ConnectProblem, DbError};
use sqlx::postgres::PgConnectOptions;

fn parts_from_env() -> DatabaseParts {
    let url = std::env::var("DATABASE_URL").unwrap();
    let rest = url.split_once("://").unwrap().1;
    let (credentials, location) = rest.rsplit_once('@').unwrap();
    let (user, password) = credentials.split_once(':').unwrap();
    let (address, database) = location.split_once('/').unwrap();
    let (host, port) = address.rsplit_once(':').unwrap();
    DatabaseParts {
        host: host.to_string(),
        port: port.parse().unwrap(),
        user: user.to_string(),
        password: password.to_string(),
        database: database.to_string(),
    }
}

fn outcome<T>(result: Result<T, DbError>) -> (Option<ConnectProblem>, String) {
    match result {
        Ok(_) => (None, "conectó sin error".into()),
        Err(err) => (err.problem(), format!("error de sqlx: {err:?}")),
    }
}

async fn problem(parts: &DatabaseParts) -> (Option<ConnectProblem>, String) {
    let config = DatabaseConfig {
        url: parts.to_url(),
        max_connections: 1,
    };
    outcome(db::connect(&config).await)
}

async fn listing_problem(parts: &DatabaseParts) -> (Option<ConnectProblem>, String) {
    outcome(db::list_databases(parts).await)
}

#[test]
fn builds_urls_from_parts() {
    let parts = DatabaseParts {
        host: "db.ejemplo.edu".into(),
        port: 5433,
        user: "ateneo".into(),
        password: "clave".into(),
        database: "repositorio".into(),
    };

    assert_eq!(
        parts.to_url(),
        "postgres://ateneo:clave@db.ejemplo.edu:5433/repositorio"
    );
}

#[test]
fn encodes_special_characters() {
    let parts = DatabaseParts {
        host: "localhost".into(),
        port: 5432,
        user: "ana pérez".into(),
        password: "p@ss:w/rd#?%".into(),
        database: "mi base".into(),
    };
    let url = parts.to_url();

    let options: PgConnectOptions = url.parse().unwrap();
    assert_eq!(options.get_username(), "ana pérez");
    assert_eq!(options.get_database(), Some("mi base"));
    assert_eq!(options.get_host(), "localhost");
    assert_eq!(
        redact_url(&url),
        "postgres://ana%20p%C3%A9rez:***@localhost:5432/mi%20base"
    );
}

#[test]
fn empty_password_is_left_out() {
    let parts = DatabaseParts {
        host: "localhost".into(),
        port: 5432,
        user: "ateneo".into(),
        password: String::new(),
        database: "ateneo".into(),
    };

    assert_eq!(parts.to_url(), "postgres://ateneo@localhost:5432/ateneo");
}

#[test]
fn wraps_ipv6_hosts() {
    let parts = DatabaseParts {
        host: "::1".into(),
        port: 5432,
        user: "a".into(),
        password: String::new(),
        database: "b".into(),
    };

    assert_eq!(parts.to_url(), "postgres://a@[::1]:5432/b");
}

#[test]
fn debug_hides_the_password() {
    let mut parts = parts_from_env();
    parts.password = "muy-secreta".into();

    assert!(!format!("{parts:?}").contains("muy-secreta"));
}

#[test]
fn validates_hosts() {
    assert_eq!(validate_host(" localhost ").unwrap(), "localhost");
    assert!(validate_host("").is_err());
    assert!(validate_host("postgres://localhost").is_err());
    assert!(validate_host("usuario@localhost").is_err());
    assert!(validate_host("mi servidor").is_err());
}

#[tokio::test]
async fn connects_with_parts() {
    let parts = parts_from_env();

    let (problem, detail) = problem(&parts).await;
    assert_eq!(problem, None, "{detail}");
}

#[tokio::test]
async fn reports_wrong_password() {
    let mut parts = parts_from_env();
    parts.password = "incorrecta".into();

    let (problem, detail) = problem(&parts).await;
    assert_eq!(problem, Some(ConnectProblem::BadCredentials), "{detail}");
}

#[tokio::test]
async fn reports_missing_database() {
    let mut parts = parts_from_env();
    parts.database = "ateneo_no_existe".into();

    let (problem, detail) = problem(&parts).await;
    assert_eq!(problem, Some(ConnectProblem::DatabaseMissing), "{detail}");
}

#[tokio::test]
async fn reports_no_server() {
    let mut parts = parts_from_env();
    parts.host = "127.0.0.1".into();
    parts.port = 1;

    let (problem, detail) = problem(&parts).await;
    assert_eq!(problem, Some(ConnectProblem::NoServer), "{detail}");
}

#[tokio::test]
async fn lists_databases_without_templates() {
    let mut parts = parts_from_env();
    let own = parts.database.clone();
    parts.database = "postgres".into();

    let names = db::list_databases(&parts).await.unwrap();

    assert!(names.contains(&own));
    assert!(names.contains(&"postgres".to_string()));
    assert!(
        !names
            .iter()
            .any(|name| name == "template0" || name == "template1")
    );
}

#[tokio::test]
async fn listing_reports_wrong_password() {
    let mut parts = parts_from_env();
    parts.database = "postgres".into();
    parts.password = "incorrecta".into();

    let (problem, detail) = listing_problem(&parts).await;
    assert_eq!(problem, Some(ConnectProblem::BadCredentials), "{detail}");
}

#[tokio::test]
async fn listing_reports_missing_maintenance_database() {
    let mut parts = parts_from_env();
    parts.database = "ateneo_no_existe".into();

    let (problem, detail) = listing_problem(&parts).await;
    assert_eq!(problem, Some(ConnectProblem::DatabaseMissing), "{detail}");
}

#[test]
fn a_cut_connection_is_not_reported_as_no_server() {
    let io_problem = |kind| db::connect_problem(&sqlx::Error::Io(io::Error::from(kind)));

    for kind in [
        io::ErrorKind::ConnectionReset,
        io::ErrorKind::ConnectionAborted,
        io::ErrorKind::UnexpectedEof,
        io::ErrorKind::BrokenPipe,
    ] {
        assert_eq!(io_problem(kind), ConnectProblem::ConnectionLost, "{kind:?}");
    }
    for kind in [
        io::ErrorKind::ConnectionRefused,
        io::ErrorKind::HostUnreachable,
        io::ErrorKind::NetworkUnreachable,
        io::ErrorKind::AddrNotAvailable,
        io::ErrorKind::NotFound,
    ] {
        assert_eq!(io_problem(kind), ConnectProblem::NoServer, "{kind:?}");
    }
}

#[test]
fn classifies_timeouts() {
    assert_eq!(
        db::connect_problem(&sqlx::Error::PoolTimedOut),
        ConnectProblem::Timeout
    );
    assert_eq!(
        db::connect_problem(&sqlx::Error::Io(io::Error::from(io::ErrorKind::TimedOut))),
        ConnectProblem::Timeout
    );
    assert_eq!(
        DbError::ConnectTimeout.problem(),
        Some(ConnectProblem::Timeout)
    );
}

#[test]
fn recognizes_peer_authentication() {
    assert_eq!(
        db::server_problem(
            Some("28000"),
            "Peer authentication failed for user \"ateneo\""
        ),
        ConnectProblem::PeerAuthentication
    );
    assert_eq!(
        db::server_problem(
            Some("28000"),
            "la autentificación Peer falló para el usuario «ateneo»"
        ),
        ConnectProblem::PeerAuthentication
    );
    assert_eq!(
        db::server_problem(
            Some("28000"),
            "no pg_hba.conf entry for host \"10.0.0.5\", user \"ateneo\""
        ),
        ConnectProblem::BadCredentials
    );
    assert_eq!(
        db::server_problem(
            Some("28000"),
            "no pg_hba.conf entry for host \"10.0.0.5\", user \"peer\""
        ),
        ConnectProblem::BadCredentials
    );
    assert_eq!(
        db::server_problem(
            Some("28P01"),
            "password authentication failed for user \"peer\""
        ),
        ConnectProblem::BadCredentials
    );
    assert_eq!(
        db::server_problem(Some("3D000"), "database \"x\" does not exist"),
        ConnectProblem::DatabaseMissing
    );
    assert_eq!(db::server_problem(None, "peer"), ConnectProblem::Other);
}

#[test]
fn recognizes_urls_that_use_localhost() {
    assert!(db::uses_localhost(
        "postgres://ateneo:clave@localhost:5432/ateneo"
    ));
    assert!(db::uses_localhost("postgresql://ateneo@LOCALHOST/ateneo"));
    assert!(!db::uses_localhost(
        "postgres://ateneo:clave@127.0.0.1:5432/ateneo"
    ));
    assert!(!db::uses_localhost(
        "postgres://ateneo@db.ejemplo.edu/ateneo"
    ));
    assert!(!db::uses_localhost("no es una url"));
}

#[test]
fn detects_listening_servers() {
    let parts = parts_from_env();

    assert!(db::is_listening(
        &parts.host,
        parts.port,
        Duration::from_secs(1)
    ));
    assert!(!db::is_listening(
        "127.0.0.1",
        1,
        Duration::from_millis(300)
    ));
}
