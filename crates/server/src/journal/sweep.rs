//! Retention: calls older than `journal.retention_days` are removed.
//!
//! The sweep runs at start and then hourly, only where the deployment keeps a
//! journal, and waits with [`crate::shutdown::idle`] so a draining deployment
//! stops it. Each statement removes a bounded batch, oldest first, and passes
//! over rows another statement holds; a pass ends at a short batch.

use std::time::Duration;

use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::state::SharedState;

/// How often the sweep runs unless the deployment says otherwise.
const SWEEP_INTERVAL: Duration = Duration::from_secs(3_600);
/// The variable that says otherwise, in seconds.
const SWEEP_INTERVAL_VARIABLE: &str = "DONAT_CALL_LOG_SWEEP_SECONDS";
/// How many rows one statement removes.
const SWEEP_BATCH: i64 = 5_000;

/// One batch of removals: `$1` is the most rows it removes, `$2` the days a
/// call is kept.
pub(crate) const REMOVE_STATEMENT: &str = "\
delete from donat.call_log
 where id in (select id from donat.call_log
               where started_at < now() - make_interval(days => $2::int)
               order by started_at
               limit $1::bigint
               for update skip locked)";

fn sweep_interval(raw: Option<&str>) -> Duration {
    raw.and_then(|raw| raw.trim().parse::<u64>().ok())
        .map(|seconds| Duration::from_secs(seconds.max(1)))
        .unwrap_or(SWEEP_INTERVAL)
}

/// Remove, on `client`, every call older than `days`, in batches, until a
/// batch is short or `stop` says to.
pub(crate) async fn remove_expired(
    client: &impl tokio_postgres::GenericClient,
    days: i32,
    stop: impl Fn() -> bool,
) -> Result<u64, tokio_postgres::Error> {
    let mut removed = 0;
    while !stop() {
        let batch = client
            .execute(REMOVE_STATEMENT, &[&SWEEP_BATCH, &days])
            .await?;
        removed += batch;
        if batch < SWEEP_BATCH.unsigned_abs() {
            break;
        }
    }
    Ok(removed)
}

/// Start the sweep, or nothing when the deployment keeps no journal.
pub async fn spawn(state: SharedState, shutdown: CancellationToken, tasks: &TaskTracker) {
    if state.engine_snapshot().await.journal.is_none() {
        return;
    }
    tasks.spawn(async move { run(state, shutdown).await });
}

async fn run(state: SharedState, shutdown: CancellationToken) {
    let interval = sweep_interval(std::env::var(SWEEP_INTERVAL_VARIABLE).ok().as_deref());
    tracing::info!(
        target: "donat::journal",
        interval_seconds = interval.as_secs(),
        "call journal sweep started"
    );
    loop {
        match sweep(&state, &shutdown).await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(target: "donat::journal", removed, "call journal swept"),
            Err(error) => {
                tracing::warn!(target: "donat::journal", %error, "the call journal sweep failed");
            }
        }
        if !crate::shutdown::idle(interval, &shutdown).await {
            tracing::info!(target: "donat::journal", "call journal sweep stopped");
            return;
        }
    }
}

/// One pass, as the engine is now: a redeploy may have moved the journal,
/// changed its days, or taken it away.
async fn sweep(state: &SharedState, shutdown: &CancellationToken) -> Result<u64, String> {
    let engine = state.engine_snapshot().await;
    let Some(store) = engine.journal.clone() else {
        return Ok(0);
    };
    let days = i32::try_from(store.declared.retention_days).unwrap_or(i32::MAX);
    let client = store
        .pool(&engine)?
        .get()
        .await
        .map_err(|error| error.to_string())?;
    remove_expired(&**client, days, || shutdown.is_cancelled())
        .await
        .map_err(|error| super::database_error(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sweep_runs_hourly_unless_told_otherwise() {
        assert_eq!(sweep_interval(None), Duration::from_secs(3_600));
        assert_eq!(sweep_interval(Some("5")), Duration::from_secs(5));
        assert_eq!(sweep_interval(Some("0")), Duration::from_secs(1));
        assert_eq!(sweep_interval(Some("later")), Duration::from_secs(3_600));
    }

    #[test]
    fn the_sweep_statement() {
        insta::assert_snapshot!("sweep_remove", REMOVE_STATEMENT);
    }
}
