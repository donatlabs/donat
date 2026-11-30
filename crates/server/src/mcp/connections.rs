//! `describe_my_connections`: the outside apps a person's processes use with
//! their own account (ADR declarative-saas/102).
//!
//! A connector instance whose `config.oauth2` says `holder: person` is called
//! with the account of the person who started the process making the
//! request. Which of those accounts a person has connected is theirs to see,
//! and only theirs: the tool answers for the caller's own session, read the
//! way a request reads it, and names no other person.
//!
//! It is published to a role that may start a process with such a request —
//! a role in that process's `permissions:` — because only a start by one of
//! those roles keeps the person a request is made for. A role that starts
//! none is not offered a list of accounts it would never use.

use std::time::Duration;

use donat_metadata::upstreams::DESCRIBE_MY_CONNECTIONS;
use donat_metadata::{ConnectorInstance, Metadata, ProcessForEachState, ProcessStateOperation};
use donat_schema::Session;
use serde_json::{Value as Json, json};

use super::{mcp_role_allowed, tool_err};
use crate::credentials::declaration::Holder;
use crate::state::SharedState;

/// How long the tool waits for the tenant registry or the credential store.
const BUDGET: Duration = Duration::from_secs(10);

/// The connector instances held per person that `role` may use, each with
/// the processes `role` may start that call it, in declaration order.
fn used_by<'a>(metadata: &'a Metadata, role: &str) -> Vec<(&'a ConnectorInstance, Vec<&'a str>)> {
    let mut used: Vec<(&ConnectorInstance, Vec<&str>)> = metadata
        .connectors
        .iter()
        .filter(|instance| {
            instance
                .config
                .oauth2
                .as_ref()
                .is_some_and(|oauth2| oauth2.per_person())
        })
        .map(|instance| (instance, Vec::new()))
        .collect();
    for process in &metadata.processes {
        let roles: Vec<String> = process
            .permissions
            .iter()
            .map(|permission| permission.role.clone())
            .collect();
        if !mcp_role_allowed(&roles, &metadata.inherited_roles, role) {
            continue;
        }
        for state in &process.states {
            let connector = match &state.operation {
                ProcessStateOperation::Request { request } => &request.connector,
                ProcessStateOperation::ForEach { for_each } => match for_each.as_ref() {
                    ProcessForEachState::Request { request, .. } => &request.connector,
                    ProcessForEachState::Command { .. } => continue,
                },
                _ => continue,
            };
            if let Some((_, processes)) = used
                .iter_mut()
                .find(|(instance, _)| &instance.name == connector)
                && !processes.contains(&process.name.as_str())
            {
                processes.push(process.name.as_str());
            }
        }
    }
    used.retain(|(_, processes)| !processes.is_empty());
    used
}

/// `describe_my_connections`, for a role that may start a process calling a
/// connector instance held per person.
pub(crate) fn describe_def(metadata: &Metadata, role: &str) -> Option<Json> {
    if used_by(metadata, role).is_empty() {
        return None;
    }
    Some(json!({
        "name": DESCRIBE_MY_CONNECTIONS,
        "title": "Describe my connections",
        "description": "List the outside apps the processes you start use with your own account: for each, whether your account there is connected, which account it is, and where you connect it yourself when you may. A process you start whose account is not connected stops before anything is sent. Nothing is called. Returns {\"connections\": [...]}.",
        "annotations": {
            "title": "Describe my connections",
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        },
        "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
    }))
}

/// Call `describe_my_connections`, when `name` is it.
pub(crate) async fn call(
    state: &SharedState,
    session: &Session,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if name != DESCRIBE_MY_CONNECTIONS {
        return None;
    }
    let metadata = state.engine.read().await.metadata.clone();
    if describe_def(&metadata, &session.role).is_none() {
        return Some(tool_err("tool is not available for this role", None));
    }
    if let Err(message) = super::tool_arguments(params, &[]) {
        return Some(tool_err(message, None));
    }
    let var = |name: &str| session.var(name).map(str::to_owned);
    let mut connections = Vec::new();
    for (instance, processes) in used_by(&metadata, &session.role) {
        let mut entry = json!({
            "name": instance.name,
            "connected": false,
            "used_by": processes,
        });
        if let Some(url) = crate::connect::connector_connect_url(state, &metadata, &instance.name) {
            entry["connect_url"] = json!(url);
        }
        if let Some(subject) = connected_as(state, instance, &var).await {
            entry["connected"] = json!(true);
            // The person's own account at the provider — their id there,
            // never a donat identity — so they can see which is bound.
            entry["connected_as"] = json!(subject);
        }
        connections.push(entry);
    }
    Some(super::tool_ok(json!({ "connections": connections })))
}

/// The provider account the caller's own credential at `instance` is, when
/// it is connected and usable.
async fn connected_as(
    state: &SharedState,
    instance: &ConnectorInstance,
    var: &(dyn Fn(&str) -> Option<String> + Sync),
) -> Option<String> {
    let runtime = state.connectors.credentials()?;
    let Ok(Holder::Person { tenant, person }) =
        super::gateway::person_holder(state, runtime, &instance.name, var, BUDGET).await
    else {
        return None;
    };
    let client = tokio::time::timeout(BUDGET, runtime.pool().get())
        .await
        .ok()?
        .ok()?;
    crate::credentials::store::connected_accounts(
        &**client,
        runtime.source(),
        &instance.module,
        std::slice::from_ref(&instance.name),
        &tenant,
        &person,
    )
    .await
    .ok()?
    .into_iter()
    .next()
    .map(|(_, subject)| subject)
}
