// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use ateneo_core::db::QueryProblem;
use ateneo_core::jobs::Summary;
use ateneo_core::module::{Health, Known, LIMIT, Modules, Overview, State};
use sqlx::PgPool;
use sqlx::types::time::{OffsetDateTime, UtcOffset};

use crate::exit::Exit;
use crate::i18n::{t, tr};
use crate::status::{count, warning};
use crate::terminal::marks;

const KINDS_SHOWN: usize = 10;

pub async fn show(pool: &PgPool, pending_migrations: bool) -> Result<(), Exit> {
    let now = OffsetDateTime::now_utc();
    let overview = crate::modules::registry().overview(pool, now, LIMIT).await;
    println!();
    for line in lines(&overview, pending_migrations) {
        println!("{line}");
    }
    if is_failing(&overview, pending_migrations) {
        return Err(Exit::Reported);
    }
    Ok(())
}

fn is_failing(overview: &Overview, pending_migrations: bool) -> bool {
    let unreadable =
        |problem: QueryProblem| problem != QueryProblem::MissingTable || !pending_migrations;
    let queue = overview.queue.as_ref().err().copied();
    let modules = overview.modules.as_ref().err().copied();
    queue.into_iter().chain(modules).any(unreadable)
        || overview
            .modules
            .iter()
            .flat_map(|modules| &modules.known)
            .any(|module| matches!(module.state, State::On(Health::Failing(_))))
}

fn lines(overview: &Overview, pending_migrations: bool) -> Vec<String> {
    let mut lines = match &overview.queue {
        Ok(summary) => queue_lines(summary),
        Err(QueryProblem::MissingTable) if pending_migrations => vec![t("status-queue-missing")],
        Err(problem) => vec![tr("status-queue-unreadable", &[("code", code(*problem))])],
    };
    match &overview.modules {
        Ok(modules) => lines.extend(module_lines(modules)),
        Err(QueryProblem::MissingTable) if pending_migrations => {
            lines.push(t("status-modules-missing"));
        }
        Err(problem) => lines.push(tr("status-modules-unreadable", &[("code", code(*problem))])),
    }
    lines
}

fn code(problem: QueryProblem) -> String {
    problem.as_str().to_string()
}

fn moment(value: OffsetDateTime) -> String {
    let value = value.to_offset(UtcOffset::UTC);
    format!(
        "{} {:02}:{:02} UTC",
        value.date(),
        value.hour(),
        value.minute()
    )
}

fn queue_lines(summary: &Summary) -> Vec<String> {
    if *summary == Summary::default() {
        return vec![t("status-queue-empty")];
    }
    let marks = marks();
    let line = |id: &str, mark: &str, count: i64, since: Option<OffsetDateTime>| {
        (count > 0).then(|| {
            tr(
                id,
                &[
                    ("mark", mark.to_string()),
                    ("count", count.to_string()),
                    ("since", since.map_or_else(String::new, moment)),
                ],
            )
        })
    };
    let states = [
        line(
            "status-queue-ready",
            marks.neutral,
            summary.ready,
            summary.ready_since,
        ),
        line(
            "status-queue-scheduled",
            marks.neutral,
            summary.scheduled,
            None,
        ),
        line("status-queue-paused", marks.neutral, summary.paused, None),
        line("status-queue-running", marks.neutral, summary.running, None),
        line(
            "status-queue-stuck",
            marks.bad,
            summary.stuck,
            summary.stuck_since,
        ),
        line("status-queue-done", marks.good, summary.done, None),
        line("status-queue-failed", marks.bad, summary.failed, None),
    ];
    let mut lines = vec![t("status-queue")];
    lines.extend(states.into_iter().flatten());
    lines.extend(summary.failures.iter().take(KINDS_SHOWN).map(|failures| {
        tr(
            "status-queue-failed-kind",
            &[
                ("kind", failures.kind.clone()),
                ("count", failures.count.to_string()),
                ("last", moment(failures.last)),
            ],
        )
    }));
    let hidden = summary.failures.len().saturating_sub(KINDS_SHOWN);
    if hidden > 0 {
        lines.push(tr(
            "status-queue-failed-more",
            &[("count", count(hidden).to_string())],
        ));
    }
    if summary.stuck > 0 {
        lines.push(warning(t("status-queue-stuck-warning")));
    }
    lines
}

fn module_lines(modules: &Modules) -> Vec<String> {
    if modules.known.is_empty() && modules.unknown.is_empty() {
        return vec![t("status-modules-none")];
    }
    let mut lines = vec![t("status-modules")];
    lines.extend(modules.known.iter().map(module_line));
    lines.extend(modules.unknown.iter().map(|id| {
        tr(
            "status-module-unknown",
            &[("mark", marks().neutral.to_string()), ("id", id.clone())],
        )
    }));
    lines
}

fn module_line(module: &Known) -> String {
    let marks = marks();
    let (id, mark, detail) = match &module.state {
        State::Off => ("status-module-off", marks.neutral, String::new()),
        State::Waiting(missing) => ("status-module-waiting", marks.bad, missing.join(", ")),
        State::On(Health::Good) => ("status-module-good", marks.good, String::new()),
        State::On(Health::Warning(code)) => {
            ("status-module-warning", marks.neutral, (*code).to_string())
        }
        State::On(Health::Failing(code)) => {
            ("status-module-failing", marks.bad, (*code).to_string())
        }
    };
    tr(
        id,
        &[
            ("mark", mark.to_string()),
            ("name", module.name.to_string()),
            ("id", module.id.to_string()),
            ("detail", detail),
        ],
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ateneo_core::jobs::Failures;

    use super::*;

    fn at(minutes: u64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap() + Duration::from_mins(minutes)
    }

    fn overview(
        queue: Result<Summary, QueryProblem>,
        modules: Result<Modules, QueryProblem>,
    ) -> Overview {
        Overview { queue, modules }
    }

    fn modules(states: Vec<State>) -> Modules {
        Modules {
            known: states
                .into_iter()
                .map(|state| Known {
                    id: "prueba",
                    name: "Módulo",
                    state,
                })
                .collect(),
            unknown: Vec::new(),
        }
    }

    #[test]
    fn an_empty_report_takes_two_lines() {
        let empty = overview(Ok(Summary::default()), Ok(Modules::default()));

        assert_eq!(
            lines(&empty, false),
            [
                "Cola de tareas: vacía",
                "Módulos: esta versión no trae ninguno",
            ]
        );
    }

    #[test]
    fn the_queue_lines_show_every_state_and_since_when() {
        let summary = Summary {
            ready: 3,
            scheduled: 1,
            paused: 2,
            running: 1,
            stuck: 2,
            done: 9,
            failed: 4,
            ready_since: Some(at(5)),
            stuck_since: Some(at(61)),
            failures: vec![Failures {
                kind: "text.extract".into(),
                count: 4,
                last: at(90),
            }],
        };

        assert_eq!(
            queue_lines(&summary),
            [
                "Cola de tareas:",
                "  - Listas para correr: 3 (la más antigua espera desde 2030-01-01 00:05 UTC)",
                "  - Programadas para después: 1",
                "  - En pausa, porque su módulo no está funcionando: 2",
                "  - En marcha: 1",
                "  x Trabadas: 2 (la más antigua, sin señales desde 2030-01-01 01:01 UTC)",
                "  + Terminadas: 9",
                "  x Fallidas: 4",
                "    text.extract: 4 (la última, 2030-01-01 01:30 UTC)",
                "Aviso: hay tareas trabadas: llevan 5 minutos o más en marcha sin dar señales. Vuelven solas a la cola, o quedan como fallidas si ya usaron todos sus intentos, cuando el servidor de Ateneo está funcionando.",
            ]
        );
    }

    #[test]
    fn at_most_ten_kinds_of_failed_jobs_are_listed() {
        let summary = Summary {
            failed: 12,
            failures: vec![
                Failures {
                    kind: "text.extract".into(),
                    count: 1,
                    last: at(0),
                };
                12
            ],
            ..Summary::default()
        };

        let lines = queue_lines(&summary);

        assert_eq!(lines.len(), 13, "{lines:#?}");
        assert_eq!(lines[12], "    y otros tipos de tarea: 2");
    }

    #[test]
    fn the_module_lines_show_every_state() {
        let found = Modules {
            unknown: vec!["antiguo".into()],
            ..modules(vec![
                State::On(Health::Good),
                State::On(Health::Warning("disk_low")),
                State::On(Health::Failing("timeout")),
                State::Waiting(vec!["dos", "tres"]),
                State::Off,
            ])
        };

        assert_eq!(
            module_lines(&found),
            [
                "Módulos:",
                "  + Módulo (prueba): encendido y funcionando",
                "  - Módulo (prueba): encendido, con un aviso (disk_low)",
                "  x Módulo (prueba): encendido, pero falla (timeout)",
                "  x Módulo (prueba): encendido, pero espera a que se active: dos, tres",
                "  - Módulo (prueba): apagado",
                "  - antiguo: está en la base, pero esta versión de Ateneo no lo trae",
            ]
        );
    }

    #[test]
    fn missing_tables_are_normal_only_with_pending_migrations() {
        let missing = overview(
            Err(QueryProblem::MissingTable),
            Err(QueryProblem::MissingTable),
        );

        assert_eq!(
            lines(&missing, true),
            [
                "Cola de tareas: todavía no existe; se crea al aplicar las migraciones pendientes.",
                "Módulos: todavía no hay datos; se crean al aplicar las migraciones pendientes.",
            ]
        );
        assert!(!is_failing(&missing, true));
        assert_eq!(
            lines(&missing, false),
            [
                "Cola de tareas: no se pudo leer (missing_table)",
                "Módulos: no se pudieron leer (missing_table)",
            ]
        );
        assert!(is_failing(&missing, false));
    }

    #[test]
    fn it_fails_only_when_something_does_not_work_now() {
        let old_problems = Summary {
            stuck: 1,
            failed: 3,
            ..Summary::default()
        };
        let warnings = modules(vec![
            State::On(Health::Warning("disk_low")),
            State::Waiting(vec!["dos"]),
            State::Off,
        ]);
        assert!(!is_failing(
            &overview(Ok(old_problems), Ok(warnings)),
            false
        ));

        for problem in [QueryProblem::Timeout, QueryProblem::DatabaseError] {
            for pending in [false, true] {
                let queue = overview(Err(problem), Ok(Modules::default()));
                let table = overview(Ok(Summary::default()), Err(problem));
                assert!(is_failing(&queue, pending), "{problem:?}");
                assert!(is_failing(&table, pending), "{problem:?}");
            }
        }
        let failing = modules(vec![
            State::On(Health::Good),
            State::On(Health::Failing("panic")),
        ]);
        assert!(is_failing(
            &overview(Ok(Summary::default()), Ok(failing)),
            false
        ));
    }
}
