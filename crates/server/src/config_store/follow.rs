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
//! first builds what start-up would build from the release — the connector
//! and storage registries, and the whole engine against them — and if that
//! fails it keeps the release before and says why on the release, as for a
//! swap that fails. If it succeeds it waits its turn: processes stop one at a
//! time (an advisory lock), and one stops only while another is ready to
//! answer, or when there is no other ([`SERVING_TABLE`]). Then it stops the
//! way a `SIGTERM` stops it — drained — with exit code 75, and its supervisor
//! (the cell's, Kubernetes', a compose `restart:` policy) starts it again on
//! the current release.

use std::time::Duration;

use tokio_util::task::TaskTracker;

use super::apply::{CURRENT_CHANNEL, report_unserved};
use super::{Editing, PrivateDir, anonymous_editor, current_release, editors, listen, write_dir};
use crate::state::SharedState;

/// How long a process waits for a notification before it looks anyway: one
/// missed while the connection was down is found on the next look.
const LOOK_AGAIN: Duration = Duration::from_secs(30);

/// Where each process serving from the store says it is there.
const SERVING_TABLE: &str = "donat_config.serving_process";

/// How often a process says it is there, and how long a silent one counts.
const HEARTBEAT: Duration = Duration::from_secs(5);
const ALIVE: &str = "15 seconds";

/// Held while a process stops to start again, so processes stop one at a
/// time: a session lock, released when the stopping process's connection
/// closes as it exits.
const RESTART_LOCK: i64 = 0x646f_6e61_7472_7374; // "donatrst"

/// Follow the current release, when this process serves from one.
pub fn spawn(state: SharedState, phases: crate::shutdown::Shutdown, tasks: &TaskTracker) {
    let Some(editing) = state.configuration.read().ok().and_then(|e| e.clone()) else {
        return;
    };
    let id = uuid::Uuid::new_v4();
    {
        let (state, database_url, phases) =
            (state.clone(), editing.database_url.clone(), phases.clone());
        tasks.spawn(async move { heartbeat(state, database_url, id, phases).await });
    }
    tasks.spawn(async move { run(state, editing.database_url, id, phases).await });
}

/// Say this process is there, and whether it answers, until it stops.
async fn heartbeat(
    state: SharedState,
    database_url: String,
    id: uuid::Uuid,
    phases: crate::shutdown::Shutdown,
) {
    let mut client = None;
    loop {
        if client.is_none() {
            client = super::db::connect(&database_url).await.ok();
        }
        if let Some(db) = client.as_ref() {
            let release = state
                .configuration
                .read()
                .ok()
                .and_then(|editing| editing.as_ref().map(|editing| editing.release));
            let said = db
                .execute(
                    &format!(
                        "INSERT INTO {SERVING_TABLE} (id, release, ready, seen_at) VALUES ($1, $2, $3, now())
                         ON CONFLICT (id) DO UPDATE SET release = $2, ready = $3, seen_at = now()"
                    ),
                    &[&id, &release, &phases.is_ready()],
                )
                .await;
            if said.is_err() {
                client = None;
            }
        }
        if !crate::shutdown::idle(HEARTBEAT, &phases.stopping).await {
            break;
        }
    }
    if let Ok(db) = super::db::connect(&database_url).await {
        let _ = db
            .execute(
                &format!("DELETE FROM {SERVING_TABLE} WHERE id = $1"),
                &[&id],
            )
            .await;
    }
}

/// Wait until this process may stop: the restart lock held, and another
/// process ready to answer — or none there at all. `None` if the process is
/// stopping anyway first. The lock's connection is kept open until the
/// process exits.
async fn restart_turn(
    database_url: &str,
    id: uuid::Uuid,
    shutdown: &tokio_util::sync::CancellationToken,
) -> anyhow::Result<Option<()>> {
    let db = super::db::connect(database_url).await?;
    tokio::select! {
        locked = db.execute("SELECT pg_advisory_lock($1)", &[&RESTART_LOCK]) => { locked?; }
        _ = shutdown.cancelled() => return Ok(None),
    }
    loop {
        let row = db
            .query_one(
                &format!(
                    "SELECT count(*) FILTER (WHERE ready), count(*) FROM {SERVING_TABLE}
                      WHERE id <> $1 AND seen_at > now() - interval '{ALIVE}'"
                ),
                &[&id],
            )
            .await?;
        let (ready, there): (i64, i64) = (row.get(0), row.get(1));
        if ready > 0 || there == 0 {
            break;
        }
        if !crate::shutdown::idle(Duration::from_secs(1), shutdown).await {
            return Ok(None);
        }
    }
    // Held until the process exits: the next one waits for this one's
    // connection to close.
    Box::leak(Box::new(db));
    Ok(Some(()))
}

async fn run(
    state: SharedState,
    database_url: String,
    id: uuid::Uuid,
    phases: crate::shutdown::Shutdown,
) {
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
            Ok(Followed::Restart) => match restart_turn(&database_url, id, &shutdown).await {
                Ok(Some(())) => {
                    crate::shutdown::RESTART_REQUESTED
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    phases.begin(crate::shutdown::readiness_delay());
                    return;
                }
                Ok(None) => return,
                Err(error) => tracing::warn!(
                    error = %format!("{error:#}"),
                    "could not take a turn to start again; looking again later"
                ),
            },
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
    donat_storage::StorageRegistry::build(metadata)?.check_directories()?;
    // And the engine itself, its catalogs read, against that registry.
    state.check_candidate(metadata.clone(), &registry).await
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
        // Compared as served: the same normalising the snapshot went through.
        let mut next = metadata.clone();
        crate::state::ensure_default_source(&mut next);
        crate::state::normalize_metadata_sources(&mut next);
        let changed = built_at_start_up(&served, &next);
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
