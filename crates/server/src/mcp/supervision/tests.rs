use std::collections::{BTreeMap, HashMap};

use donat_catalog::{Catalog, ColumnInfo, RelationKind, TableInfo};
use donat_metadata::{McpMetadata, Metadata};
use serde_json::json;

use super::*;

fn table(schema: &str, name: &str, columns: &[&str]) -> (String, TableInfo) {
    (
        format!("{schema}.{name}"),
        TableInfo {
            schema: schema.to_string(),
            name: name.to_string(),
            relation_kind: RelationKind::Table,
            columns: columns
                .iter()
                .map(|name| ColumnInfo {
                    name: name.to_string(),
                    pg_type: "text".to_string(),
                    pg_typmod: -1,
                    native_type: None,
                    nullable: false,
                    has_default: false,
                })
                .collect(),
            primary_key: vec!["id".to_string()],
            unique_keys: vec![],
            foreign_keys: vec![],
        },
    )
}

/// One source's database: `pet`, and the engine table when `migrated`.
fn catalog(migrated: bool) -> Catalog {
    let mut tables = BTreeMap::from([table("public", "pet", &["id", "name", "price"])]);
    if migrated {
        tables.extend([table("donat", "approval_request", &["id"])]);
    }
    Catalog {
        enums: Default::default(),
        tables,
        functions: BTreeMap::new(),
    }
}

fn source(name: &str, tables: serde_json::Value) -> serde_json::Value {
    json!({
        "name": name,
        "kind": "postgres",
        "configuration": { "connection_info": { "database_url": "postgres://unused" } },
        "tables": tables,
    })
}

/// Two sources, `pet` tracked in `shop`, and `mcp` as the `mcp.yaml`.
fn deployment(mcp: &str) -> Metadata {
    let mut metadata: Metadata = serde_json::from_value(json!({
        "version": 3,
        "sources": [
            source("default", json!([])),
            source("shop", json!([{ "table": { "schema": "public", "name": "pet" } }])),
        ],
    }))
    .expect("the deployment deserializes");
    metadata.mcp = serde_yaml::from_str::<McpMetadata>(mcp).expect("mcp.yaml parses");
    metadata
}

const SUPERVISED_UPDATE: &str = "\
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - { operation: update, name: pets_update, description: Change pets., permissions: [clerk], approval: { by: [manager] } }
";

#[test]
fn a_supervised_tool_needs_the_engine_table_in_the_source_it_writes() {
    let metadata = deployment(SUPERVISED_UPDATE);
    let catalogs = HashMap::from([
        ("default".to_string(), catalog(true)),
        ("shop".to_string(), catalog(false)),
    ]);
    assert_eq!(
        approval_problem(&metadata, &catalogs).as_deref(),
        Some(
            "approval on tool `pets_update` needs donat.approval_request in source `shop`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
        )
    );
    let catalogs = HashMap::from([("shop".to_string(), catalog(true))]);
    assert_eq!(approval_problem(&metadata, &catalogs), None);
    // A source whose database was not read is held to nothing.
    let catalogs = HashMap::from([("default".to_string(), catalog(false))]);
    assert_eq!(approval_problem(&metadata, &catalogs), None);
}

#[test]
fn a_deployment_that_supervises_nothing_needs_no_table() {
    let metadata = deployment(
        "preview:\n  permissions: [clerk]\ntable_tools:\n  - table: { schema: public, name: pet }\n    operations:\n      - { operation: update, name: pets_update, description: Change pets., permissions: [clerk] }\n",
    );
    let catalogs = HashMap::from([("shop".to_string(), catalog(false))]);
    assert_eq!(approval_problem(&metadata, &catalogs), None);
}
