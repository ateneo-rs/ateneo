// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::HashMap;
use std::time::Duration;

use ateneo_core::db::detect::{
    self, Address, DOCKER_HOSTS, ENV_PGDATABASE, ENV_PGHOST, ENV_PGPORT, ENV_PGUSER, LOCAL_HOST,
    LOCAL_IPV4, MAINTENANCE_DATABASE, SUGGESTED_NAME,
};

fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = vars
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    move |name| map.get(name).cloned()
}

#[test]
fn without_hints_only_localhost_is_tried() {
    assert_eq!(
        detect::candidates(env(&[]), false),
        vec![Address::new(LOCAL_HOST, 5432)]
    );
}

#[test]
fn pghost_and_pgport_come_first() {
    let candidates = detect::candidates(
        env(&[(ENV_PGHOST, "db.ejemplo.edu"), (ENV_PGPORT, "6543")]),
        false,
    );

    assert_eq!(
        candidates,
        vec![
            Address::new("db.ejemplo.edu", 6543),
            Address::new(LOCAL_HOST, 6543),
            Address::new(LOCAL_HOST, 5432),
        ]
    );
}

#[test]
fn docker_adds_the_usual_service_names() {
    let candidates = detect::candidates(env(&[]), true);

    for host in DOCKER_HOSTS {
        assert!(candidates.contains(&Address::new(host, 5432)));
    }
    assert_eq!(candidates.last(), Some(&Address::new(LOCAL_HOST, 5432)));
}

#[test]
fn ignores_sockets_and_invalid_ports() {
    let candidates = detect::candidates(
        env(&[(ENV_PGHOST, "/var/run/postgresql"), (ENV_PGPORT, "cero")]),
        false,
    );

    assert_eq!(candidates, vec![Address::new(LOCAL_HOST, 5432)]);
}

#[test]
fn suggests_ateneo_or_pguser() {
    assert_eq!(detect::suggested_user(env(&[])), SUGGESTED_NAME);
    assert_eq!(
        detect::suggested_user(env(&[(ENV_PGUSER, "biblioteca")])),
        "biblioteca"
    );
    assert_eq!(
        detect::suggested_user(env(&[(ENV_PGUSER, "  ")])),
        SUGGESTED_NAME
    );
}

#[test]
fn lists_databases_from_postgres_or_pgdatabase() {
    assert_eq!(detect::maintenance_database(env(&[])), MAINTENANCE_DATABASE);
    assert_eq!(
        detect::maintenance_database(env(&[(ENV_PGDATABASE, "repositorio")])),
        "repositorio"
    );
    assert_eq!(
        detect::maintenance_database(env(&[(ENV_PGDATABASE, " ")])),
        MAINTENANCE_DATABASE
    );
}

#[test]
fn other_server_suggests_localhost_and_default_port() {
    assert_eq!(detect::default_address(), Address::new(LOCAL_HOST, 5432));
}

#[test]
fn puts_ateneo_first_and_keeps_the_rest_in_order() {
    let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();

    assert_eq!(
        detect::database_choices(names(&["biblioteca", "postgres", "ateneo", "tesis"])),
        names(&["ateneo", "biblioteca", "postgres", "tesis"])
    );
    assert_eq!(
        detect::database_choices(names(&["biblioteca", "postgres"])),
        names(&["biblioteca", "postgres"])
    );
    assert!(detect::database_choices(Vec::new()).is_empty());
}

fn running() -> Address {
    let url = std::env::var("DATABASE_URL").unwrap();
    let location = url.rsplit_once('@').unwrap().1;
    let (host, port) = location
        .split_once('/')
        .unwrap()
        .0
        .rsplit_once(':')
        .unwrap();
    Address::new(host, port.parse().unwrap())
}

#[test]
fn recognizes_localhost() {
    assert!(detect::is_localhost("localhost"));
    assert!(detect::is_localhost(" LocalHost "));
    assert!(!detect::is_localhost(LOCAL_IPV4));
    assert!(!detect::is_localhost("localhost.ejemplo.edu"));
}

#[test]
fn localhost_becomes_ipv4_when_it_answers() {
    let running = running();
    assert_eq!(running.host, LOCAL_IPV4);
    let timeout = Duration::from_millis(500);

    let local = Address::new(LOCAL_HOST, running.port);
    assert_eq!(
        detect::ipv4_instead_of_localhost(&local, timeout),
        Some(running.clone())
    );
    assert_eq!(detect::detect(&[local], timeout), vec![running.clone()]);

    assert_eq!(
        detect::ipv4_instead_of_localhost(&Address::new(LOCAL_HOST, 1), timeout),
        None
    );
    assert_eq!(
        detect::ipv4_instead_of_localhost(&Address::new("db.ejemplo.edu", running.port), timeout),
        None
    );
    assert_eq!(detect::ipv4_instead_of_localhost(&running, timeout), None);
}

#[test]
fn detect_returns_every_listening_address() {
    let running = running();

    let found = detect::detect(
        &[
            running.clone(),
            Address::new("127.0.0.1", 1),
            running.clone(),
        ],
        Duration::from_millis(500),
    );
    assert_eq!(found, vec![running.clone(), running]);

    assert!(detect::detect(&[Address::new("127.0.0.1", 1)], Duration::from_millis(300)).is_empty());
}
