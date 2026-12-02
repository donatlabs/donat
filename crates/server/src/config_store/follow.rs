//! A serving process follows the current release (spec 022 phase 3): when the
//! applier makes another release current it says so on
//! [`CURRENT_CHANNEL`](super::apply::CURRENT_CHANNEL), and every process
//! serving from the database builds a candidate from that release and swaps
//! it in without a restart. A candidate that cannot be built leaves the
//! snapshot being served whole, and the release says why.
//!
//! What is built once, at start-up — connector instances and their
//! credentials, `mcp.yaml`'s upstreams, file storage, durable process
//! workers, cron triggers and event delivery — is not swapped: a release that
//! changes any of it is served by starting the process again. The process
//! first builds what start-up would build from the release; if that fails it
//! keeps the release before and says why on the release, as for a swap that
//! fails. If it succeeds it stops the way a `SIGTERM` stops it — drained —
//! and its supervisor (the cell's, Kubernetes', a compose `restart:` policy)
//! starts it again on the current release.

use std::time::Duration;

use tokio_util::task::TaskTracker;

use super::apply::{CURRENT_CHANNEL, report_unserved};
use super::{Editing, PrivateDir, anonymous_editor, current_release, editors, listen, write_dir};
use crate::state::SharedState;

/// How long a process waits for a notification before it looks anyway: one
/// missed while the connection was down is found on the next look.
const LOOK_AGAIN: Duration = Duration::from_secs(30);

/// Follow the current release, when this process serves from one.
pub fn spawn(state: SharedState, phases: crate::shutdown::Shutdown, tasks: &TaskTracker) {
    let Some(editing) = state.configuration.read().ok().and_then(|e| e.clone()) else {
        return;
    };
    tasks.spawn(async move { run(state, editing.database_url, phases).await });
}

async fn run(state: SharedState, database_url: String, phases: crate::shutdown::Shutdown) {
    let shutdown = phases.stopping.clone();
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
        match follow_once(&state, &database_url, &mut unserved).await {
            Ok(Followed::Restart) => {
                phases.begin(crate::shutdown::readiness_delay());
                return;
            }
            Ok(Followed::Served) => {}
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "could not read the current release")
            }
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

/// What following the current release asks of the process.
enum Followed {
    /// Served, swapped in, or nothing to do.
    Served,
    /// The release changes what is built at start-up: start again.
    Restart,
}

/// What `next` changes, against `served`, among the things built once at
/// start-up. Empty when a swap serves it.
pub fn built_at_start_up(
    served: &donat_metadata::Metadata,
    next: &donat_metadata::Metadata,
) -> Vec<&'static str> {
    fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
        serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
    }
    fn event_triggers(metadata: &donat_metadata::Metadata) -> serde_json::Value {
        serde_json::Value::Array(
            metadata
                .sources
                .iter()
                .flat_map(|source| {
                    source
                        .tables
                        .iter()
                        .filter(|t| !t.event_triggers.is_empty())
                        .map(move |t| serde_json::json!([source.name, t.table, t.event_triggers]))
                })
                .collect(),
        )
    }
    let mut changed = Vec::new();
    if !same(&served.connectors, &next.connectors) {
        changed.push("connectors");
    }
    if !same(&served.processes, &next.processes) {
        changed.push("processes");
    }
    if !same(&served.mcp.upstreams, &next.mcp.upstreams) {
        changed.push("mcp upstreams");
    }
    if !same(&served.storage, &next.storage) {
        changed.push("storage");
    }
    if !same(&served.cron_triggers, &next.cron_triggers) {
        changed.push("cron triggers");
    }
    if event_triggers(served) != event_triggers(next) {
        changed.push("event triggers");
    }
    changed
}

/// Build what start-up would build from `metadata`, to know a restart serves
/// it before stopping a process that serves the release before.
async fn start_up_would_build(
    state: &SharedState,
    metadata: &donat_metadata::Metadata,
) -> anyhow::Result<()> {
    let mut registry = crate::connectors::ConnectorRegistry::build(metadata)?;
    registry
        .attach_credentials(metadata, &state.default_url)
        .await?;
    registry
        .attach_upstream_credentials(metadata, &state.default_url)
        .await?;
    donat_storage::StorageRegistry::build(metadata)?;
    Ok(())
}

/// Serve the current release if it is not the one served.
async fn follow_once(
    state: &SharedState,
    database_url: &str,
    unserved: &mut Option<i64>,
) -> anyhow::Result<Followed> {
    let serving = state
        .configuration
        .read()
        .ok()
        .and_then(|editing| editing.as_ref().map(|editing| editing.release));
    let Some(current) = current_release(database_url).await? else {
        return Ok(Followed::Served);
    };
    if serving == Some(current.number) {
        return Ok(Followed::Served);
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
        let served = state.engine_snapshot().await.metadata.clone();
        let changed = built_at_start_up(&served, &metadata);
        if !changed.is_empty() {
            start_up_would_build(state, &metadata).await?;
            return anyhow::Ok(Err(changed));
        }
        state.serve_metadata(metadata).await?;
        anyhow::Ok(Ok(editors))
    }
    .await;
    match built {
        Ok(Err(changed)) => {
            tracing::info!(
                release = number,
                changed = %changed.join(", "),
                "release {number} changes what is built at start-up; stopping to start again on it"
            );
            return Ok(Followed::Restart);
        }
        Ok(Ok(editors)) => {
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
    Ok(Followed::Served)
}

#[cfg(test)]
mod tests {
    use super::built_at_start_up;

    fn metadata(yaml: &str) -> donat_metadata::Metadata {
        serde_json::from_value(serde_yaml::from_str::<serde_json::Value>(yaml).unwrap()).unwrap()
    }

    #[test]
    fn what_start_up_builds_is_named_and_the_rest_is_swapped() {
        let served = metadata("version: 3\nsources: []\n");
        assert!(built_at_start_up(&served, &served).is_empty());
        let with_cron = metadata(
            "version: 3\nsources: []\ncron_triggers:\n  - { name: nightly, webhook: 'http://x', schedule: '0 0 * * *' }\n",
        );
        assert_eq!(built_at_start_up(&served, &with_cron), ["cron triggers"]);
        let with_collection = metadata(
            "version: 3\nsources: []\nquery_collections:\n  - { name: c, definition: { queries: [] } }\n",
        );
        assert!(built_at_start_up(&served, &with_collection).is_empty());
    }
}
