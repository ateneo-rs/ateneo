// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use std::{io, thread};

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgListener, PgPoolOptions};
use sqlx::types::Uuid;
use sqlx::types::time::OffsetDateTime;
use tokio::runtime::Handle;
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{Instant, MissedTickBehavior, interval, interval_at, sleep, timeout};

use super::periodic;
use super::queue::{self, CHANNEL, Job, LOCK_TIMEOUT};

pub const PARALLEL: usize = 2;
pub const CONNECTIONS: u32 = 3;
pub const APPLICATION_NAME: &str = "ateneo-jobs";
pub const PANIC: &str = "panic";
pub const NO_THREAD: &str = "no_thread";
pub const INVALID_ERROR: &str = "invalid_error";

type Outcome = Result<(), &'static str>;
type Work = Pin<Box<dyn Future<Output = Outcome> + Send>>;
type Handler = Arc<dyn Fn(Task) -> Work + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub review: Duration,
    pub renew: Duration,
    pub retry: Duration,
    pub grace: Duration,
    pub cancel: Duration,
    pub database: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            review: Duration::from_secs(30),
            renew: Duration::from_mins(1),
            retry: Duration::from_secs(5),
            grace: Duration::from_secs(30),
            cancel: Duration::from_secs(5),
            database: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Task {
    pub job: Job,
    pool: PgPool,
}

impl Task {
    pub async fn set_progress(&self, percent: u8) -> sqlx::Result<bool> {
        queue::set_progress(&self.pool, &self.job, percent).await
    }
}

pub struct Workers {
    options: PgConnectOptions,
    handlers: BTreeMap<&'static str, Handler>,
    daily: Vec<&'static str>,
    timing: Timing,
}

impl Workers {
    pub fn new(pool: &PgPool) -> Self {
        Self {
            options: (*pool.connect_options())
                .clone()
                .application_name(APPLICATION_NAME),
            handlers: BTreeMap::new(),
            daily: Vec::new(),
            timing: Timing::default(),
        }
    }

    #[must_use]
    pub fn timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }

    #[must_use]
    pub fn handle<F, Fut>(mut self, kind: &'static str, work: F) -> Self
    where
        F: Fn(Task) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Outcome> + Send + 'static,
    {
        self.handlers
            .insert(kind, Arc::new(move |task| Box::pin(work(task))));
        self
    }

    #[must_use]
    pub fn daily<F, Fut>(mut self, kind: &'static str, work: F) -> Self
    where
        F: Fn(Task) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Outcome> + Send + 'static,
    {
        self.daily.push(kind);
        self.handle(kind, work)
    }

    pub fn start(self) -> Result<Running, getrandom::Error> {
        let mut id = [0; 16];
        getrandom::fill(&mut id)?;
        let pool = PgPoolOptions::new()
            .max_connections(CONNECTIONS)
            .acquire_timeout(self.timing.database)
            .connect_lazy_with(self.options);
        let queue = Queue {
            pool,
            worker: Uuid::from_bytes(id),
            handlers: self.handlers,
            daily: self.daily,
            timing: self.timing,
        };
        let (stop, stopping) = watch::channel(false);
        let main = tokio::spawn(queue.run(stopping));
        Ok(Running { stop, main })
    }
}

struct Queue {
    pool: PgPool,
    worker: Uuid,
    handlers: BTreeMap<&'static str, Handler>,
    daily: Vec<&'static str>,
    timing: Timing,
}

impl Queue {
    async fn run(self, mut stopping: watch::Receiver<bool>) {
        let wake = Arc::new(Notify::new());
        let mut listening = JoinSet::new();
        listening.spawn(listen(
            self.pool.clone(),
            Arc::clone(&wake),
            self.timing.retry,
        ));
        let (abort, aborting) = watch::channel(false);
        let mut running = JoinSet::new();
        let mut review = interval(self.timing.review);
        review.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                biased;
                () = signaled(&mut stopping) => break,
                _ = review.tick() => {
                    let _ = timeout(self.timing.database, self.review()).await;
                }
                () = wake.notified() => {}
                Some(_) = running.join_next() => {}
            }
            self.fill(&mut running, &aborting).await;
        }

        drop(listening);
        if timeout(self.timing.grace, drain(&mut running))
            .await
            .is_err()
        {
            let _ = abort.send(true);
            drain(&mut running).await;
        }
        let _ = timeout(self.timing.database, self.pool.close()).await;
    }

    async fn review(&self) {
        let now = OffsetDateTime::now_utc();
        let _ = queue::recover(&self.pool, now).await;
        for kind in &self.daily {
            let _ = periodic::schedule(&self.pool, kind, now).await;
        }
    }

    async fn fill(&self, running: &mut JoinSet<()>, aborting: &watch::Receiver<bool>) {
        let kinds: Vec<&str> = self.handlers.keys().copied().collect();
        while running.len() < PARALLEL {
            let claim = queue::claim(&self.pool, self.worker, &kinds, OffsetDateTime::now_utc());
            let Ok(Ok(Some(job))) = timeout(self.timing.database, claim).await else {
                return;
            };
            let Some(handler) = self.handlers.get(job.kind.as_str()) else {
                return;
            };
            let task = Task {
                job,
                pool: self.pool.clone(),
            };
            running.spawn(supervise(
                task,
                Arc::clone(handler),
                self.timing,
                aborting.clone(),
            ));
        }
    }
}

#[derive(Debug)]
pub struct Running {
    stop: watch::Sender<bool>,
    main: JoinHandle<()>,
}

impl Running {
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.main.await;
    }
}

async fn signaled(receiver: &mut watch::Receiver<bool>) {
    let _ = receiver.wait_for(|signal| *signal).await;
}

async fn drain(running: &mut JoinSet<()>) {
    while running.join_next().await.is_some() {}
}

async fn listen(pool: PgPool, wake: Arc<Notify>, retry: Duration) {
    loop {
        let _ = hear(&pool, &wake).await;
        sleep(retry).await;
    }
}

async fn hear(pool: &PgPool, wake: &Notify) -> sqlx::Result<()> {
    let mut listener = PgListener::connect_with(pool).await?;
    listener.listen(CHANNEL).await?;
    loop {
        wake.notify_one();
        listener.try_recv().await?;
    }
}

fn launch(
    handler: Handler,
    task: Task,
) -> io::Result<(oneshot::Sender<()>, oneshot::Receiver<Outcome>)> {
    let (cancel, cancelled) = oneshot::channel();
    let (report, result) = oneshot::channel();
    let runtime = Handle::current();
    thread::Builder::new()
        .name("ateneo-job".into())
        .spawn(move || {
            let outcome = runtime.block_on(async move {
                tokio::select! {
                    biased;
                    _ = cancelled => None,
                    outcome = async move { handler(task).await } => Some(outcome),
                }
            });
            if let Some(outcome) = outcome {
                let _ = report.send(outcome);
            }
        })?;
    Ok((cancel, result))
}

async fn supervise(
    task: Task,
    handler: Handler,
    timing: Timing,
    mut aborting: watch::Receiver<bool>,
) {
    let Task { job, pool } = task.clone();
    let Ok((cancel, mut result)) = launch(handler, task) else {
        save(&pool, &job, Err(NO_THREAD), timing, &mut aborting).await;
        return;
    };
    let mut renew = interval_at(Instant::now() + timing.renew, timing.renew);
    renew.set_missed_tick_behavior(MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            biased;
            outcome = &mut result => {
                let outcome = outcome.unwrap_or(Err(PANIC));
                save(&pool, &job, outcome, timing, &mut aborting).await;
                return;
            }
            () = signaled(&mut aborting) => {
                drop(cancel);
                let _ = timeout(timing.cancel, result).await;
                let _ = timeout(timing.database, queue::release(&pool, &job)).await;
                return;
            }
            _ = renew.tick() => {
                let renewal = queue::renew(&pool, &job, OffsetDateTime::now_utc());
                if let Ok(Ok(false)) = timeout(timing.database, renewal).await {
                    break;
                }
            }
        }
    }

    drop(cancel);
    tokio::select! {
        _ = result => {}
        () = signaled(&mut aborting) => {}
    }
}

async fn save(
    pool: &PgPool,
    job: &Job,
    mut outcome: Outcome,
    timing: Timing,
    aborting: &mut watch::Receiver<bool>,
) {
    let started = Instant::now();
    loop {
        match timeout(timing.database, record(pool, job, outcome)).await {
            Ok(Ok(())) => return,
            Ok(Err(err)) if outcome != Err(INVALID_ERROR) && rejected(&err) => {
                outcome = Err(INVALID_ERROR);
                continue;
            }
            _ => {}
        }
        if started.elapsed() >= LOCK_TIMEOUT {
            return;
        }
        tokio::select! {
            () = signaled(aborting) => return,
            () = sleep(timing.retry) => {}
        }
    }
}

async fn record(pool: &PgPool, job: &Job, outcome: Outcome) -> sqlx::Result<()> {
    let now = OffsetDateTime::now_utc();
    match outcome {
        Ok(()) => queue::finish(pool, job, now).await.map(drop),
        Err(code) => queue::fail(pool, job, code, now).await.map(drop),
    }
}

fn rejected(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .is_some_and(sqlx::error::DatabaseError::is_check_violation)
}
