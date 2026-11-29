//! What an agent stores: a question paired with the published tool call that
//! answered it.
//!
//! `context.store_query` in `mcp.yaml` names the roles whose agents may store.
//! The pairs are kept in `donat.stored_query`, a table the engine's own
//! migrations create and no role reads as a resource. This module holds what
//! only the engine can check about that declaration: that the table is there,
//! and that the role an unauthenticated request runs as is not among the
//! roles that store.

use std::collections::HashMap;

use donat_catalog::Catalog;
use donat_metadata::{Metadata, knowledge::stored_query_source};

/// The table the engine's migrations create for stored pairs.
const STORE_SCHEMA: &str = "donat";
const STORE_TABLE: &str = "stored_query";

/// Why a deployment that lets a role store cannot keep what is stored, when
/// it cannot: its store source has no `donat.stored_query`.
///
/// Asked when the engine compiles its state and by `donat validate`. A source
/// with no catalog here is one `validate` did not read — it introspects one
/// database — and is held to nothing; a serving engine reads every source.
pub(crate) fn store_problem(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
) -> Option<String> {
    let source = stored_query_source(metadata)?;
    let catalog = catalogs.get(source)?;
    if catalog.table(STORE_SCHEMA, STORE_TABLE).is_some() {
        return None;
    }
    Some(format!(
        "context.store_query needs {STORE_SCHEMA}.{STORE_TABLE} in source `{source}`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
    ))
}

/// Why a deployment may not start with `unauthorized_role` as the role its
/// unauthenticated requests run as, when `context.store_query` hands that role
/// the write tool.
///
/// A stored pair is kept for a person and served back to that person. A
/// request nothing authenticated is nobody in particular, so what it stored
/// would be everybody's who arrives the same way.
pub fn unauthorized_store_role(
    metadata: &Metadata,
    unauthorized_role: Option<&str>,
) -> Option<String> {
    let role = unauthorized_role?;
    let store = metadata.mcp.context.as_ref()?.store_query.as_ref()?;
    crate::mcp::mcp_role_allowed(&store.permissions, &metadata.inherited_roles, role).then(|| {
        format!(
            "context.store_query is published to `{role}`, the role an unauthenticated request runs as; a stored query belongs to a person"
        )
    })
}
