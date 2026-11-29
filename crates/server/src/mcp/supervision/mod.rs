//! Actions under supervision (spec 014): what a deployment that publishes a
//! tool with `approval:` needs from the engine.
//!
//! A call that waits for a person is kept in `donat.approval_request`, a
//! table the engine's own migrations create, in the database of the source
//! the supervised tools write — so that claiming a request and making the
//! call it holds can share one transaction. This module holds what only the
//! engine can check about that: that the table is there.

use std::collections::HashMap;

use donat_catalog::Catalog;
use donat_metadata::Metadata;
use donat_metadata::supervision::{APPROVAL_TABLE_NAME, APPROVAL_TABLE_SCHEMA, supervised_tools};

/// The first supervised tool and the source its waiting calls are kept in,
/// or nothing when no tool declares `approval:`.
///
/// The source is the tenanted source in a tenanted deployment, else the source
/// that tracks the table of the first supervised table tool, else the only
/// Postgres source, else `default`.
fn approval_source(metadata: &Metadata) -> Option<(&str, &str)> {
    let (tool, _, _) = supervised_tools(&metadata.mcp).next()?;
    if let Some(tenancy) = &metadata.tenancy {
        return Some((tool, tenancy.source.as_str()));
    }
    let tracking = metadata
        .mcp
        .table_tools
        .iter()
        .find(|entry| entry.operations.iter().any(|op| op.approval.is_some()))
        .and_then(|entry| {
            metadata.sources.iter().find(|source| {
                source.tables.iter().any(|table| {
                    table.table.schema() == entry.table.schema()
                        && table.table.name() == entry.table.name()
                })
            })
        });
    if let Some(source) = tracking {
        return Some((tool, source.name.as_str()));
    }
    let mut postgres = metadata
        .sources
        .iter()
        .filter(|source| source.kind == donat_metadata::SourceKind::Postgres);
    match (postgres.next(), postgres.next()) {
        (Some(only), None) => Some((tool, only.name.as_str())),
        _ => Some((tool, "default")),
    }
}

/// Why a deployment that supervises a tool cannot keep a waiting call, when
/// it cannot: the source the calls are kept in has no
/// `donat.approval_request`.
///
/// Asked when the engine compiles its state and by `donat validate`. A source
/// with no catalog here is one `validate` did not read — it introspects one
/// database — and is held to nothing; a serving engine reads every source.
pub(crate) fn approval_problem(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
) -> Option<String> {
    let (tool, source) = approval_source(metadata)?;
    let catalog = catalogs.get(source)?;
    if catalog
        .table(APPROVAL_TABLE_SCHEMA, APPROVAL_TABLE_NAME)
        .is_some()
    {
        return None;
    }
    Some(format!(
        "approval on tool `{tool}` needs {APPROVAL_TABLE_SCHEMA}.{APPROVAL_TABLE_NAME} in source `{source}`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
    ))
}

#[cfg(test)]
mod tests;
