// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use sqlx::postgres::{PgArguments, PgPool};
use sqlx::query::Query;
use sqlx::{Postgres, Result};

pub const BATCH: u16 = 1000;

pub(crate) async fn delete_in_batches(
    pool: &PgPool,
    delete: impl Fn() -> Query<'static, Postgres, PgArguments>,
) -> Result<u64> {
    let mut total = 0;
    loop {
        let deleted = delete().execute(pool).await?.rows_affected();
        total += deleted;
        if deleted < u64::from(BATCH) {
            return Ok(total);
        }
    }
}
