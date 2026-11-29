//! Expiry and history of calls that waited (spec 014 §10).
//!
//! A request waits seven days. Every statement already treats a waiting
//! request past its expiry as expired, so correctness never waits on this:
//! the sweep only writes down what is already true, and removes what nobody
//! needs any more — a request decided, or expired, more than thirty days
//! ago — so that what a person asked, and the session they asked it under,
//! do not outlive their use.
//!
//! The sweep runs at start and then hourly, only where some tool declares
//! `approval:`, and waits with [`crate::shutdown::idle`] so a draining
//! deployment stops it. `donat approvals forget --expired` runs the same
//! statements once, for a database no engine sweeps any more.

use std::time::Duration;

use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::state::SharedState;

/// How long a decided or expired request is kept, in days.
pub(crate) const HISTORY_DAYS: i32 = 30;
/// How often the sweep runs unless the deployment says otherwise.
const SWEEP_INTERVAL: Duration = Duration::from_secs(3_600);
/// The environment variable that says otherwise, in seconds: a test needs to
/// watch a pass finish.
const SWEEP_INTERVAL_VARIABLE: &str = "DONAT_APPROVAL_SWEEP_SECONDS";
/// How many rows one statement of a pass changes. A batch shorter than this
/// is the end of that statement's part of the pass.
const SWEEP_BATCH: i64 = 1_000;

/// One batch of expiries: `$1` is the most rows it marks. Rows another
/// transaction holds — a request being approved this moment — are skipped,
/// not waited for.
pub(crate) const EXPIRE_STATEMENT: &str = "\
update donat.approval_request set status = 'expired'
 where id in (select id from donat.approval_request
               where status = 'pending' and expires_at <= now()
               order by expires_at
               limit $1::bigint
               for update skip locked)";

/// One batch of removals: `$1` is the most rows it removes, `$2` the days a
/// decided or expired request is kept.
pub(crate) const REMOVE_STATEMENT: &str = "\
delete from donat.approval_request
 where id in (select id from donat.approval_request
               where (decided_at is not null
                      and decided_at <= now() - make_interval(days => $2::int))
                  or (status = 'expired'
                      and expires_at <= now() - make_interval(days => $2::int))
               order by created_at
               limit $1::bigint
               for update skip locked)";

/// What one pass did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Swept {
    /// Waiting requests past their expiry, marked expired.
    pub(crate) expired: u64,
    /// Requests decided or expired longer ago than the history is kept,
    /// removed.
    pub(crate) removed: u64,
}

/// How long the sweep waits between passes: an hour, or what the environment
/// names in seconds — at least one.
fn sweep_interval(raw: Option<&str>) -> Duration {
    raw.and_then(|raw| raw.trim().parse::<u64>().ok())
        .map(|seconds| Duration::from_secs(seconds.max(1)))
        .unwrap_or(SWEEP_INTERVAL)
}

/// Mark, on `client`, every waiting request past its expiry expired, and
/// remove every request decided or expired more than [`HISTORY_DAYS`] ago, in
/// batches, until a batch is short or `stop` says to.
///
/// The engine's sweep is this on a timer; `donat approvals forget --expired`
/// is this once.
pub(crate) async fn remove_expired(
    client: &impl tokio_postgres::GenericClient,
    stop: impl Fn() -> bool,
) -> Result<Swept, tokio_postgres::Error> {
    let mut swept = Swept::default();
    while !stop() {
        let batch = client.execute(EXPIRE_STATEMENT, &[&SWEEP_BATCH]).await?;
        swept.expired += batch;
        if batch < SWEEP_BATCH.unsigned_abs() {
            break;
        }
    }
    while !stop() {
        let batch = client
            .execute(REMOVE_STATEMENT, &[&SWEEP_BATCH, &HISTORY_DAYS])
            .await?;
        swept.removed += batch;
        if batch < SWEEP_BATCH.unsigned_abs() {
            break;
        }
    }
    Ok(swept)
}

/// Start the sweep, or nothing when no tool declares `approval:`: there is no
/// table this deployment promised to keep. What an earlier deployment kept
/// in that database is the operator's to remove, with `donat approvals forget
/// --expired`.
pub async fn spawn(state: SharedState, shutdown: CancellationToken, tasks: &TaskTracker) {
    if state
        .engine_snapshot()
        .await
        .mcp_supervision
        .store()
        .is_none()
    {
        return;
    }
    tasks.spawn(async move { run(state, shutdown).await });
}

async fn run(state: SharedState, shutdown: CancellationToken) {
    let interval = sweep_interval(std::env::var(SWEEP_INTERVAL_VARIABLE).ok().as_deref());
    tracing::info!(
        target: "donat::mcp",
        interval_seconds = interval.as_secs(),
        "approval request sweep started"
    );
    loop {
        match sweep(&state, &shutdown).await {
            Ok(Swept {
                expired: 0,
                removed: 0,
            }) => {}
            Ok(Swept { expired, removed }) => {
                tracing::info!(target: "donat::mcp", expired, removed, "approval requests swept");
            }
            Err(error) => {
                tracing::warn!(target: "donat::mcp", %error, "the approval request sweep failed");
            }
        }
        // A row a pass did not reach is still treated as expired by every
        // statement, and the next start sweeps it. Nothing is lost by
        // stopping here.
        if !crate::shutdown::idle(interval, &shutdown).await {
            tracing::info!(target: "donat::mcp", "approval request sweep stopped");
            return;
        }
    }
}

/// One pass on the approval source, as the engine is now: a redeploy may have
/// moved the store, or taken it away.
async fn sweep(state: &SharedState, shutdown: &CancellationToken) -> Result<Swept, String> {
    let engine = state.engine_snapshot().await;
    let Some(store) = engine.mcp_supervision.store() else {
        return Ok(Swept::default());
    };
    let client = store
        .pool(&engine)?
        .get()
        .await
        .map_err(|error| error.to_string())?;
    remove_expired(&**client, || shutdown.is_cancelled())
        .await
        .map_err(super::database_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sweep_runs_hourly_unless_told_otherwise() {
        assert_eq!(sweep_interval(None), Duration::from_secs(3_600));
        assert_eq!(sweep_interval(Some("5")), Duration::from_secs(5));
        assert_eq!(sweep_interval(Some(" 0 ")), Duration::from_secs(1));
        assert_eq!(sweep_interval(Some("soon")), Duration::from_secs(3_600));
    }

    #[test]
    fn the_sweep_statements() {
        insta::assert_snapshot!("sweep_expire", EXPIRE_STATEMENT);
        insta::assert_snapshot!("sweep_remove", REMOVE_STATEMENT);
    }
}
