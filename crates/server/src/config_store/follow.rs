//! A serving process follows the current release (spec 022 phase 3): when the
//! applier makes another release current it says so on
//! [`CURRENT_CHANNEL`](super::apply::CURRENT_CHANNEL), and every process
//! serving from the database builds a candidate from that release and swaps
//! it in without a restart. A candidate that cannot be built leaves the
//! snapshot being served whole, and the release says why.
//!
//! What the swap does not restart: background loops a release turns on that
//! were not running at boot — cron triggers, event delivery, sweeps — start
//! with the next restart of the process; the swap logs which.

use std::time::Duration;

use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::apply::{CURRENT_CHANNEL, report_unserved};
use super::{Editing, PrivateDir, anonymous_editor, current_release, editors, listen, write_dir};
use crate::state::SharedState;

/// How long a process waits for a notification before it looks anyway: one
/// missed while the connection was down is found on the next look.
const LOOK_AGAIN: Duration = Duration::from_secs(30);

/// Follow the current release, when this process serves from one.
pub fn spawn(state: SharedState, shutdown: CancellationToken, tasks: &TaskTracker) {
    let Some(editing) = state.configuration.read().ok().and_then(|e| e.clone()) else {
        return;
    };
    tasks.spawn(async move { run(state, editing.database_url, shutdown).await });
}

async fn run(state: SharedState, database_url: String, shutdown: CancellationToken) {
    let mut listener = None;
    // The release this process could not serve, once said on the release: it
    // is tried again on every look, and said again only if it changes.
    let mut unserved: Option<i64> = None;
    // The kept secrets this process holds, and those it could not open,
    // said once each.
    let mut unopened: Vec<String> = Vec::new();
    let mut shadowed: Vec<String> = Vec::new();
    loop {
        if listener.is_none() {
            match listen(&database_url, CURRENT_CHANNEL).await {
                Ok(found) => listener = Some(found),
                Err(error) => {
                    tracing::warn!(%error, "cannot listen for new releases; looking again later")
                }
            }
        }
        hold_secrets(&database_url, &mut unopened, &mut shadowed).await;
        if let Err(error) = follow_once(&state, &database_url, &mut unserved).await {
            tracing::warn!(error = %format!("{error:#}"), "could not read the current release");
        }
        let heard = async {
            match listener.as_mut() {
                Some(listener) => listener.notifications.recv().await.is_some(),
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            still = heard => if !still { listener = None; },
            more = crate::shutdown::idle(LOOK_AGAIN, &shutdown) => if !more { return; },
            _ = shutdown.cancelled() => return,
        }
    }
}

/// Hold the secrets the editors keep, opened, where every credential read at
/// the moment of use looks first. Nothing to do without a sealing key.
async fn hold_secrets(database_url: &str, unopened: &mut Vec<String>, shadowed: &mut Vec<String>) {
    let Ok(key) = crate::credentials::SealingKey::from_env() else {
        return;
    };
    match super::secret::open_all(database_url, &key).await {
        Ok((opened, failed)) => {
            for variable in &failed {
                if !unopened.contains(variable) {
                    tracing::error!(%variable, "a kept secret did not open under DONAT_CREDENTIAL_KEY; it is not used");
                }
            }
            *unopened = failed;
            let now = super::secret::hold(opened);
            for variable in &now {
                if !shadowed.contains(variable) {
                    tracing::warn!(%variable, "a kept secret is set by the environment too; the environment's value is used");
                }
            }
            *shadowed = now;
        }
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "could not read the kept secrets")
        }
    }
}

/// Serve the current release if it is not the one served.
async fn follow_once(
    state: &SharedState,
    database_url: &str,
    unserved: &mut Option<i64>,
) -> anyhow::Result<()> {
    let serving = state
        .configuration
        .read()
        .ok()
        .and_then(|editing| editing.as_ref().map(|editing| editing.release));
    let Some(current) = current_release(database_url).await? else {
        return Ok(());
    };
    if serving == Some(current.number) {
        return Ok(());
    }
    let number = current.number;
    let built = async {
        let editors = editors(&current.documents)?;
        if let Some(problem) =
            anonymous_editor(number, &editors, state.unauthorized_role.as_deref())
        {
            anyhow::bail!(problem);
        }
        let dir = PrivateDir::new("donat-release")?;
        write_dir(dir.path(), &current.documents)?;
        let metadata = donat_metadata::load_metadata_dir(dir.path())
            .map_err(|error| anyhow::anyhow!("release {number} does not load: {error}"))?;
        state.serve_metadata(metadata).await?;
        anyhow::Ok(editors)
    }
    .await;
    match built {
        Ok(editors) => {
            if let Ok(mut editing) = state.configuration.write()
                && let Some(editing) = editing.as_mut()
            {
                *editing = Editing {
                    database_url: editing.database_url.clone(),
                    release: number,
                    editors,
                };
            }
            *unserved = None;
            tracing::info!(release = number, "serving release {number}");
        }
        Err(error) => {
            // The process keeps the release it serves — and its editors — and
            // tries this one again on the next look: the cause may pass.
            if *unserved != Some(number) {
                let problem = format!(
                    "a serving process could not serve release {number}, and serves the one before: {error:#}"
                );
                tracing::error!(release = number, "{problem}");
                report_unserved(database_url, number, &problem).await?;
                *unserved = Some(number);
            }
        }
    }
    Ok(())
}
