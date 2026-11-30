//! Whether a source's database holds the credential table this binary reads.
//!
//! The holder columns (spec 021 §3) came with a migration of their own. A
//! database migrated before it has the table and not the columns, and every
//! statement in [`super::store`] names them, so a deployment that declares an
//! OAuth2 credential on such a database cannot read one. `donat validate`
//! says so from the catalog, and a boot says so before it reads the store —
//! in both cases naming the migration step, not a failed query.

use std::collections::HashMap;

use donat_catalog::Catalog;
use donat_metadata::{Metadata, SourceKind};

const SCHEMA: &str = "donat";
const TABLE: &str = "connector_credential";
/// The columns the latest credential migration added.
const LATEST_COLUMNS: [&str; 2] = ["holder", "holder_tenant"];

/// The sentence for a credential store in `source` that lacks `missing`.
pub fn behind(source: &str, missing: &str) -> String {
    format!(
        "OAuth2 credentials are kept in {missing} in source `{source}`, which the engine's \
         migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
    )
}

/// What `missing` is, for a table that exists with `columns`: the table
/// itself, the holder columns, or nothing.
pub fn missing_from(columns: Option<&[String]>) -> Option<String> {
    match columns {
        None => Some(format!("{SCHEMA}.{TABLE}")),
        Some(columns) => {
            let absent: Vec<&str> = LATEST_COLUMNS
                .iter()
                .copied()
                .filter(|wanted| !columns.iter().any(|column| column == wanted))
                .collect();
            (!absent.is_empty()).then(|| {
                format!(
                    "the column{} {} of {SCHEMA}.{TABLE}",
                    if absent.len() == 1 { "" } else { "s" },
                    absent.join(" and ")
                )
            })
        }
    }
}

/// The sources whose database keeps a declared OAuth2 credential: the one
/// Postgres source connector instances bind to, when one declares
/// `config.oauth2`, and the source of each upstream's `credential.oauth2`.
pub fn credential_sources(metadata: &Metadata) -> Vec<String> {
    let mut sources = Vec::new();
    if metadata
        .connectors
        .iter()
        .any(|instance| instance.config.oauth2.is_some())
    {
        let postgres: Vec<&str> = metadata
            .sources
            .iter()
            .filter(|source| source.kind == SourceKind::Postgres)
            .map(|source| source.name.as_str())
            .collect();
        if let [only] = postgres.as_slice() {
            sources.push((*only).to_string());
        }
    }
    for upstream in &metadata.mcp.upstreams {
        if let Some(oauth2) = upstream.credential.oauth2() {
            let source = donat_metadata::upstreams::credential_source(metadata, oauth2);
            if !sources.iter().any(|known| known == source) {
                sources.push(source.to_string());
            }
        }
    }
    sources
}

/// `donat validate`'s half: every credential source this run introspected
/// holds the table and its latest columns.
pub fn catalog_problem(metadata: &Metadata, catalogs: &HashMap<String, Catalog>) -> Option<String> {
    for source in credential_sources(metadata) {
        let Some(catalog) = catalogs.get(&source) else {
            continue;
        };
        let columns: Option<Vec<String>> = catalog.table(SCHEMA, TABLE).map(|table| {
            table
                .columns
                .iter()
                .map(|column| column.name.clone())
                .collect()
        });
        if let Some(missing) = missing_from(columns.as_deref()) {
            return Some(behind(&source, &missing));
        }
    }
    None
}

/// The boot's half, on one source's database: the same question, asked of
/// `information_schema` before the store is read. `Ok(None)` when it holds
/// what this binary reads.
pub async fn database_problem<C: tokio_postgres::GenericClient>(
    client: &C,
    source: &str,
) -> Result<Option<String>, tokio_postgres::Error> {
    let rows = client
        .query(
            "SELECT column_name::text FROM information_schema.columns \
             WHERE table_schema = $1 AND table_name = $2",
            &[&SCHEMA, &TABLE],
        )
        .await?;
    let columns: Vec<String> = rows.iter().map(|row| row.get(0)).collect();
    let columns = (!columns.is_empty()).then_some(columns);
    Ok(missing_from(columns.as_deref()).map(|missing| behind(source, &missing)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_migrated_before_holders_is_named_with_the_step_that_mends_it() {
        assert_eq!(
            missing_from(None).as_deref(),
            Some("donat.connector_credential")
        );
        let before = ["source".to_string(), "subject".to_string()];
        assert_eq!(
            behind("default", &missing_from(Some(&before)).unwrap()),
            "OAuth2 credentials are kept in the columns holder and holder_tenant of \
             donat.connector_credential in source `default`, which the engine's migrations \
             create: run donat migrate --migrations-dir /usr/share/donat/migrations"
        );
        let current = [
            "source".to_string(),
            "holder".to_string(),
            "holder_tenant".to_string(),
        ];
        assert_eq!(missing_from(Some(&current)), None);
    }
}
