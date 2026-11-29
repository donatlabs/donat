//! The metric tools: the numbers a deployment declared, asked for by name.
//!
//! A deployment declares its numbers as cubes in `cubes.yaml` and publishes
//! the tools that serve them with the `metrics:` section of `mcp.yaml`, to the
//! roles that section names. `list_cubes` names the cubes a role may query and
//! `describe_cube` returns one of them whole: each measure, dimension and time
//! dimension with a readable rendering of its declaration and the type the
//! catalog gives it.
//!
//! A role sees a cube when `metrics.permissions` admits the role and the cube
//! lists it by name ([`donat_metadata::cubes_in_view`]). A cube outside that
//! view is not redacted, it is absent: it is not listed, and asking for it by
//! name gets the answer a cube nobody declared gets.
//!
//! These two tools read no row. What they return is what the deployment
//! declared, so — like the context tools, and unlike a tool that returns rows
//! — the readable result is in `content` as well as in `structuredContent`.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use donat_metadata::{Cube, CubeRows, METRIC_TOOL_NAMES, Metadata};
use donat_schema::{PlanError, Planner, Session};
use serde_json::{Map as JsonMap, Value as Json, json};

use super::{context, tool_arguments, tool_err};
use crate::state::{Engine, SharedState};

/// What `initialize` tells a client about the metric tools: one step of the
/// workflow, numbered after whatever steps come before it.
pub(super) const WORKFLOW_STEP: &str = "For named metrics, call `list_cubes` and `describe_cube`, then `query_cube`, instead of fetching rows and adding them up.";

/// The line every workflow in an `initialize` result starts with.
const WORKFLOW_HEADING: &str =
    "Follow this workflow to answer a question with this server's tools:";

/// The `instructions` of the `initialize` result.
///
/// With a `context:` section they are the context tools' — which already
/// carry the metric step when the deployment has a `metrics:` section too.
/// With `metrics:` alone they are the one step about metrics. With neither
/// there are none. `initialize` is answered before a session is resolved, so
/// every word of it is public.
pub(super) fn initialize_instructions(engine: &Engine) -> Option<String> {
    if let Some(instructions) = engine.mcp_context.initialize_instructions() {
        return Some(instructions.to_string());
    }
    engine
        .metadata
        .mcp
        .metrics
        .as_ref()
        .map(|_| format!("{WORKFLOW_HEADING}\n1. {WORKFLOW_STEP}"))
}

/// Whether `metrics.permissions` admits `role`: the metric tools are listed
/// for it and it may call them. False without a `metrics:` section.
pub(super) fn admits(metadata: &Metadata, role: &str) -> bool {
    metadata.mcp.metrics.as_ref().is_some_and(|metrics| {
        super::mcp_role_allowed(&metrics.permissions, &metadata.inherited_roles, role)
    })
}

fn annotations(title: &str) -> Json {
    json!({
        "title": title,
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

fn object_schema(properties: Json, required: &[&str]) -> Json {
    let mut schema = json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false
    });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

/// The schema of one member of a described cube. A time dimension over a
/// `timestamptz` column also says which zone its days are counted in.
fn member_schema(time_zone: bool) -> Json {
    let mut properties = JsonMap::new();
    for name in ["name", "description", "expression", "type"] {
        properties.insert(name.to_string(), json!({ "type": "string" }));
    }
    if time_zone {
        properties.insert("time_zone".to_string(), json!({ "type": "string" }));
    }
    json!({
        "type": "array",
        "items": object_schema(Json::Object(properties), &["name", "expression", "type"])
    })
}

/// The definitions of the metric tools as `tools/list` gives them, in the
/// order they are listed: after the context tools and before every tool the
/// deployment published.
pub(super) fn tool_defs() -> Vec<Json> {
    let names = json!({ "type": "array", "items": { "type": "string" } });
    let defs = vec![
        json!({
            "name": "list_cubes",
            "description": "List the cubes (declared metrics) you may query, with their measures, dimensions and time dimensions. Returns {\"cubes\": [...]}.",
            "annotations": annotations("List Cubes"),
            "inputSchema": object_schema(json!({}), &[]),
            "outputSchema": object_schema(
                json!({
                    "cubes": {
                        "type": "array",
                        "items": object_schema(
                            json!({
                                "name": { "type": "string" },
                                "base_object": { "type": "string" },
                                "measures": names,
                                "dimensions": names,
                                "time_dimensions": names
                            }),
                            &["name", "base_object", "measures", "dimensions", "time_dimensions"],
                        )
                    }
                }),
                &["cubes"],
            )
        }),
        json!({
            "name": "describe_cube",
            "description": "Return the full definition of a cube (measures, dimensions, etc).",
            "annotations": annotations("Describe Cube"),
            "inputSchema": object_schema(
                json!({
                    "name": {
                        "type": "string",
                        "description": "The cube's name, as list_cubes gives it."
                    }
                }),
                &["name"],
            ),
            "outputSchema": object_schema(
                json!({
                    "name": { "type": "string" },
                    "description": { "type": "string" },
                    "base_object": { "type": "string" },
                    "rows": {
                        "type": "string",
                        "enum": ["own", "shared"],
                        "description": "Whose rows the numbers count for your role: `own` is the caller's own rows, `shared` is the same rows for every caller holding the role."
                    },
                    "measures": member_schema(false),
                    "dimensions": member_schema(false),
                    "time_dimensions": member_schema(true)
                }),
                &["name", "base_object", "rows", "measures", "dimensions", "time_dimensions"],
            )
        }),
    ];
    debug_assert!(
        defs.iter()
            .map(|def| def["name"].as_str())
            .eq(METRIC_TOOL_NAMES[..defs.len()].iter().copied().map(Some)),
        "the metric tools are listed in the order the loader reserves their names in"
    );
    defs
}

/// Whether `text` is a name a cube or one of its members may have: letters,
/// digits and underscores, at most 64 bytes. Every declared name is one, so
/// refusing anything else reveals nothing, and what a refusal reflects back
/// is bounded and plain.
fn is_name(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// The one answer for a cube that does not exist and for a cube outside the
/// caller's view. It names what was asked for and nothing that exists.
fn cube_not_found(name: &str) -> String {
    format!("Cube '{name}' not found.")
}

/// The cube `role` asked for by `name`, when it is in the role's view.
fn cube_in_view<'a>(metadata: &'a Metadata, role: &str, name: &str) -> Result<&'a Cube, String> {
    donat_metadata::cubes_in_view(metadata, role)
        .into_iter()
        .find(|cube| cube.name == name)
        .ok_or_else(|| cube_not_found(name))
}

/// The name a cube's table goes by: the name `describe_schema` calls a model.
fn base_object(metadata: &Metadata, cube: &Cube) -> String {
    donat_metadata::cube_table(metadata, cube).map_or_else(
        || cube.table.name().to_string(),
        |(_, entry)| donat_schema::table_base_name(entry),
    )
}

/// What `list_cubes` answers `role`: every cube in its view, in name order,
/// with its members in declaration order.
fn list_cubes_result(metadata: &Metadata, role: &str) -> Json {
    let cubes: Vec<Json> = donat_metadata::cubes_in_view(metadata, role)
        .into_iter()
        .map(|cube| {
            let names = |names: Vec<&str>| Json::from(names);
            json!({
                "name": cube.name,
                "base_object": base_object(metadata, cube),
                "measures": names(cube.measures.iter().map(|m| m.name.as_str()).collect()),
                "dimensions": names(cube.dimensions.iter().map(|d| d.name.as_str()).collect()),
                "time_dimensions": names(
                    cube.time_dimensions.iter().map(|d| d.name.as_str()).collect()
                ),
            })
        })
        .collect();
    json!({ "cubes": cubes })
}

/// One member as `describe_cube` returns it: its name, its description when
/// it declares one, its declaration as one readable line, and its type.
fn member(
    name: &str,
    description: Option<&str>,
    expression: String,
    pg_type: &str,
) -> JsonMap<String, Json> {
    let mut member = JsonMap::new();
    member.insert("name".to_string(), json!(name));
    if let Some(description) = description {
        member.insert("description".to_string(), json!(description));
    }
    member.insert("expression".to_string(), json!(expression));
    member.insert("type".to_string(), json!(pg_type));
    member
}

/// What `describe_cube` answers about `cube`: the whole of it, with the types
/// the catalog gives its members and what its numbers count for the caller's
/// role.
///
/// `expression` is the declaration made readable — `sum(line_total)`,
/// `revenue / line_count`, `order.status` — and nothing executes it.
pub(super) fn describe_cube_result(
    planner: &Planner<'_>,
    cube: &Cube,
    base_object: &str,
    rows: CubeRows,
) -> Result<Json, PlanError> {
    let types = planner.cube_types(cube)?;
    let measures: Vec<Json> = cube
        .measures
        .iter()
        .zip(&types.measures)
        .map(|(measure, pg_type)| {
            Json::Object(member(
                &measure.name,
                measure.description.as_deref(),
                measure.expression(),
                pg_type,
            ))
        })
        .collect();
    let dimensions: Vec<Json> = cube
        .dimensions
        .iter()
        .zip(&types.dimensions)
        .map(|(dimension, pg_type)| {
            Json::Object(member(
                &dimension.name,
                dimension.description.as_deref(),
                dimension.column.clone(),
                pg_type,
            ))
        })
        .collect();
    let time_dimensions: Vec<Json> = cube
        .time_dimensions
        .iter()
        .zip(&types.time_dimensions)
        .map(|(dimension, pg_type)| {
            let mut member = member(
                &dimension.name,
                dimension.description.as_deref(),
                dimension.column.clone(),
                pg_type,
            );
            if let Some(zone) = &dimension.time_zone {
                member.insert("time_zone".to_string(), json!(zone));
            }
            Json::Object(member)
        })
        .collect();

    let mut described = JsonMap::new();
    described.insert("name".to_string(), json!(cube.name));
    if let Some(description) = &cube.description {
        described.insert("description".to_string(), json!(description));
    }
    described.insert("base_object".to_string(), json!(base_object));
    described.insert("rows".to_string(), json!(rows.as_str()));
    described.insert("measures".to_string(), Json::Array(measures));
    described.insert("dimensions".to_string(), Json::Array(dimensions));
    described.insert("time_dimensions".to_string(), Json::Array(time_dimensions));
    Ok(Json::Object(described))
}

/// The planner of the source a cube's table is tracked in.
fn cube_planner<'a>(engine: &'a Engine, cube: &Cube) -> Result<Planner<'a>, PlanError> {
    let unavailable = || PlanError::new("$", "unexpected", "the cube's source is not available");
    let (source, _) = donat_metadata::cube_table(&engine.metadata, cube).ok_or_else(unavailable)?;
    engine
        .compiled
        .as_deref()
        .ok_or_else(unavailable)?
        .source_planner(&engine.metadata, &engine.catalogs, &source.name)
}

/// The `name` argument of `describe_cube`.
fn name_arg(args: &Json) -> Result<&str, String> {
    let Some(value) = args.get("name").filter(|value| !value.is_null()) else {
        return Err("missing required argument 'name'".to_string());
    };
    let name = value.as_str().ok_or("'name' must be a string")?;
    if !is_name(name) {
        return Err("'name' must match [A-Za-z0-9_]{1,64}".to_string());
    }
    Ok(name)
}

fn describe_cube(engine: &Engine, role: &str, params: &Json) -> Result<Json, String> {
    let args = tool_arguments(params, &["name"])?;
    let name = name_arg(&args)?;
    let metadata = &engine.metadata;
    let cube = cube_in_view(metadata, role, name)?;
    // The load proved the cube lists the role, and the boot that every member
    // resolves; neither can fail here for a cube that is served.
    let rows = cube.rows_for(role).ok_or_else(|| cube_not_found(name))?;
    let planner = cube_planner(engine, cube).map_err(|error| error.message)?;
    describe_cube_result(&planner, cube, &base_object(metadata, cube), rows)
        .map_err(|error| error.message)
}

/// Answer a call to one of the metric tools, or nothing when `name` is not
/// one of them — or when the deployment has no `metrics:` section, in which
/// case the names are nobody's and the call is an unknown tool like any other.
///
/// A role the section does not admit is told what a business tool hidden from
/// it says, and nothing about what the tool would have answered: the role is
/// looked at before the arguments are.
pub(super) async fn call(
    state: &SharedState,
    session: &Session,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if !METRIC_TOOL_NAMES.contains(&name) {
        return None;
    }
    let engine = state.engine_snapshot().await;
    engine.metadata.mcp.metrics.as_ref()?;
    if !admits(&engine.metadata, &session.role) {
        return Some(tool_err("tool is not available for this role", None));
    }
    let described = match name {
        "list_cubes" => {
            tool_arguments(params, &[]).map(|_| list_cubes_result(&engine.metadata, &session.role))
        }
        "describe_cube" => describe_cube(&engine, &session.role, params),
        _ => return None,
    };
    Some(match described {
        Ok(result) => context::tool_result(result),
        Err(message) => tool_err(message, None),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use donat_catalog::{Catalog, ColumnInfo, ForeignKey, RelationKind, TableInfo};

    use super::*;

    fn column(name: &str, pg_type: &str) -> ColumnInfo {
        ColumnInfo {
            name: name.to_string(),
            pg_type: pg_type.to_string(),
            pg_typmod: -1,
            native_type: None,
            nullable: false,
            has_default: false,
        }
    }

    fn table(
        name: &str,
        columns: &[(&str, &str)],
        foreign_keys: Vec<ForeignKey>,
    ) -> (String, TableInfo) {
        (
            format!("public.{name}"),
            TableInfo {
                schema: "public".to_string(),
                name: name.to_string(),
                relation_kind: RelationKind::Table,
                columns: columns
                    .iter()
                    .map(|(name, pg_type)| column(name, pg_type))
                    .collect(),
                primary_key: vec!["id".to_string()],
                unique_keys: vec![],
                foreign_keys,
            },
        )
    }

    /// `order_item` references `orders`.
    fn catalogs() -> HashMap<String, Catalog> {
        let catalog = Catalog {
            tables: BTreeMap::from([
                table(
                    "orders",
                    &[
                        ("id", "int4"),
                        ("customer_id", "text"),
                        ("status", "text"),
                        ("created_at", "timestamptz"),
                        ("shipped_on", "date"),
                    ],
                    vec![],
                ),
                table(
                    "order_item",
                    &[
                        ("id", "int4"),
                        ("order_id", "int4"),
                        ("quantity", "int4"),
                        ("line_total", "numeric"),
                        ("weight", "float4"),
                    ],
                    vec![ForeignKey {
                        constraint_name: "order_item_order_id_fkey".to_string(),
                        column_mapping: BTreeMap::from([(
                            "order_id".to_string(),
                            "id".to_string(),
                        )]),
                        referenced_schema: "public".to_string(),
                        referenced_table: "orders".to_string(),
                    }],
                ),
            ]),
            functions: BTreeMap::new(),
        };
        HashMap::from([("default".to_string(), catalog)])
    }

    /// `staff` reads every order line and may aggregate; `customer` reads the
    /// lines of their own orders and may aggregate; `clerk` reads every line
    /// and is in no cube; `guest` is not admitted to the metric tools. The
    /// order table goes by the name `purchase`.
    fn deployment() -> Metadata {
        let own = json!({ "customer_id": { "_eq": "X-Donat-User-Id" } });
        let mut metadata: Metadata = serde_json::from_value(json!({
            "version": 3,
            "sources": [{
                "name": "default",
                "kind": "postgres",
                "configuration": {},
                "tables": [
                    {
                        "table": { "schema": "public", "name": "orders" },
                        "configuration": { "custom_name": "purchase" },
                        "select_permissions": [
                            { "role": "staff", "permission": { "columns": "*", "filter": {} } },
                            { "role": "customer", "permission": { "columns": "*", "filter": own } }
                        ]
                    },
                    {
                        "table": { "schema": "public", "name": "order_item" },
                        "object_relationships": [{
                            "name": "order",
                            "using": { "foreign_key_constraint_on": "order_id" }
                        }],
                        "select_permissions": [
                            { "role": "staff", "permission": {
                                "columns": "*", "filter": {}, "allow_aggregations": true
                            } },
                            { "role": "customer", "permission": {
                                "columns": "*", "filter": { "order": own }, "allow_aggregations": true
                            } },
                            { "role": "clerk", "permission": {
                                "columns": "*", "filter": {}, "allow_aggregations": true
                            } },
                            { "role": "guest", "permission": { "columns": ["id"], "filter": {} } }
                        ]
                    }
                ]
            }],
            "cubes": [
                {
                    "name": "order_lines",
                    "description": "Order lines sold, and what they earned.",
                    "table": { "schema": "public", "name": "order_item" },
                    "measures": [
                        { "name": "revenue", "description": "What the lines earned.",
                          "aggregate": "sum", "column": "line_total" },
                        { "name": "units", "aggregate": "sum", "column": "quantity" },
                        { "name": "line_count", "aggregate": "count" },
                        { "name": "orders", "aggregate": "count_distinct", "column": "order_id" },
                        { "name": "big_lines", "aggregate": "count",
                          "filter": { "quantity": { "_gt": 1 } } },
                        { "name": "heaviest", "aggregate": "max", "column": "weight" },
                        { "name": "mean_weight", "aggregate": "avg", "column": "weight" },
                        { "name": "mean_units", "aggregate": "avg", "column": "quantity" },
                        { "name": "average_line",
                          "ratio": { "numerator": "revenue", "denominator": "line_count" } }
                    ],
                    "dimensions": [
                        { "name": "status", "description": "The order's status.",
                          "column": "order.status" },
                        { "name": "quantity", "column": "quantity" }
                    ],
                    "time_dimensions": [
                        { "name": "ordered_at", "column": "order.created_at", "time_zone": "UTC" },
                        { "name": "shipped_on", "column": "order.shipped_on" }
                    ],
                    "permissions": [
                        { "role": "staff", "rows": "shared" },
                        { "role": "customer", "rows": "own" }
                    ]
                },
                {
                    "name": "baskets",
                    "table": { "schema": "public", "name": "orders" },
                    "measures": [{ "name": "order_count", "aggregate": "count" }],
                    "permissions": [{ "role": "auditor", "rows": "shared" }]
                }
            ],
            "mcp": { "metrics": { "permissions": ["staff", "customer", "clerk"] } }
        }))
        .expect("metadata deserializes");
        metadata.mcp.mark_configured();
        metadata
    }

    fn described(metadata: &Metadata, role: &str, name: &str) -> Json {
        let catalogs = catalogs();
        let cube = cube_in_view(metadata, role, name).expect("the cube is in the role's view");
        let (source, _) = donat_metadata::cube_table(metadata, cube).expect("a tracked table");
        let planner = Planner::for_source(metadata, source, &catalogs[&source.name]);
        describe_cube_result(
            &planner,
            cube,
            &base_object(metadata, cube),
            cube.rows_for(role).expect("the cube lists the role"),
        )
        .expect("the cube's members resolve")
    }

    #[test]
    fn the_metric_tools_are_defined_in_the_order_their_names_are_reserved_in() {
        let defs = tool_defs();
        let names: Vec<&str> = defs
            .iter()
            .map(|def| def["name"].as_str().expect("a tool has a name"))
            .collect();
        assert_eq!(names, METRIC_TOOL_NAMES[..names.len()]);
        let titles: Vec<&str> = defs
            .iter()
            .map(|def| def["annotations"]["title"].as_str().expect("a title"))
            .collect();
        assert_eq!(
            titles,
            ["List Cubes", "Describe Cube", "Query Cube"][..titles.len()]
        );
        for def in &defs {
            // Every one is read-only and says so in full.
            assert_eq!(
                def["annotations"],
                json!({
                    "title": def["annotations"]["title"],
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                }),
                "{def}"
            );
            // None takes an argument it does not declare.
            assert_eq!(def["inputSchema"]["additionalProperties"], json!(false));
            assert_eq!(def["outputSchema"]["type"], json!("object"));
        }
    }

    #[test]
    fn a_role_is_admitted_by_the_metrics_section_and_by_nothing_else() {
        let mut metadata = deployment();
        for role in ["staff", "customer", "clerk"] {
            assert!(admits(&metadata, role), "{role}");
        }
        assert!(!admits(&metadata, "guest"));
        assert!(!admits(&metadata, "nobody"));
        // An inherited role is admitted through a role it is composed of, as
        // it is to a published tool.
        metadata.inherited_roles = serde_json::from_value(json!([
            { "role_name": "lead", "role_set": ["staff"] }
        ]))
        .expect("inherited roles");
        assert!(admits(&metadata, "lead"));
        // Without the section nobody is.
        metadata.mcp.metrics = None;
        assert!(!admits(&metadata, "staff"));
    }

    #[test]
    fn list_cubes_names_the_cubes_in_the_callers_view() {
        let metadata = deployment();
        assert_eq!(
            list_cubes_result(&metadata, "staff"),
            json!({ "cubes": [{
                "name": "order_lines",
                "base_object": "order_item",
                "measures": [
                    "revenue", "units", "line_count", "orders", "big_lines", "heaviest",
                    "mean_weight", "mean_units", "average_line"
                ],
                "dimensions": ["status", "quantity"],
                "time_dimensions": ["ordered_at", "shipped_on"]
            }] })
        );
        assert_eq!(
            list_cubes_result(&metadata, "customer"),
            list_cubes_result(&metadata, "staff")
        );
        // Admitted to the tools and listed by no cube: an empty list, which
        // names nothing — not the cube it may not use, nor that one exists.
        assert_eq!(
            list_cubes_result(&metadata, "clerk"),
            json!({ "cubes": [] })
        );
        // A role the section does not admit has no view at all.
        assert_eq!(
            list_cubes_result(&metadata, "guest"),
            json!({ "cubes": [] })
        );
    }

    #[test]
    fn list_cubes_is_in_name_order_and_names_a_table_as_the_schema_does() {
        let mut metadata = deployment();
        metadata.cubes[1].permissions = serde_json::from_value(json!([
            { "role": "staff", "rows": "shared" }
        ]))
        .expect("permissions");
        let listed = list_cubes_result(&metadata, "staff");
        let cubes = listed["cubes"].as_array().expect("cubes");
        // Declared second, listed first; its table is tracked as `orders` and
        // goes by `purchase`.
        assert_eq!(cubes[0]["name"], json!("baskets"));
        assert_eq!(cubes[0]["base_object"], json!("purchase"));
        assert_eq!(cubes[0]["dimensions"], json!([]));
        assert_eq!(cubes[0]["time_dimensions"], json!([]));
        assert_eq!(cubes[1]["name"], json!("order_lines"));
    }

    #[test]
    fn describe_cube_renders_each_declaration_and_computes_each_type() {
        let metadata = deployment();
        assert_eq!(
            described(&metadata, "staff", "order_lines"),
            json!({
                "name": "order_lines",
                "description": "Order lines sold, and what they earned.",
                "base_object": "order_item",
                "rows": "shared",
                "measures": [
                    { "name": "revenue", "description": "What the lines earned.",
                      "expression": "sum(line_total)", "type": "numeric" },
                    { "name": "units", "expression": "sum(quantity)", "type": "int8" },
                    { "name": "line_count", "expression": "count(*)", "type": "int8" },
                    { "name": "orders", "expression": "count_distinct(order_id)", "type": "int8" },
                    { "name": "big_lines",
                      "expression": "count(*) where {\"quantity\":{\"_gt\":1}}", "type": "int8" },
                    { "name": "heaviest", "expression": "max(weight)", "type": "float4" },
                    { "name": "mean_weight", "expression": "avg(weight)", "type": "float8" },
                    { "name": "mean_units", "expression": "avg(quantity)", "type": "numeric" },
                    { "name": "average_line", "expression": "revenue / line_count",
                      "type": "numeric" }
                ],
                "dimensions": [
                    { "name": "status", "description": "The order's status.",
                      "expression": "order.status", "type": "text" },
                    { "name": "quantity", "expression": "quantity", "type": "int4" }
                ],
                "time_dimensions": [
                    { "name": "ordered_at", "expression": "order.created_at",
                      "type": "timestamptz", "time_zone": "UTC" },
                    { "name": "shipped_on", "expression": "order.shipped_on", "type": "date" }
                ]
            })
        );
    }

    #[test]
    fn describe_cube_keeps_the_reference_key_order() {
        // A client that prints the object prints it in this order.
        let metadata = deployment();
        let described = described(&metadata, "staff", "order_lines");
        let keys: Vec<&str> = described
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "name",
                "description",
                "base_object",
                "rows",
                "measures",
                "dimensions",
                "time_dimensions"
            ]
        );
        let measure: Vec<&str> = described["measures"][0]
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(measure, ["name", "description", "expression", "type"]);
    }

    #[test]
    fn describe_cube_says_whose_rows_the_callers_numbers_count() {
        let metadata = deployment();
        let staff = described(&metadata, "staff", "order_lines");
        let customer = described(&metadata, "customer", "order_lines");
        assert_eq!(staff["rows"], json!("shared"));
        assert_eq!(customer["rows"], json!("own"));
        // Nothing else differs between the two.
        let mut same = customer.clone();
        same["rows"] = json!("shared");
        assert_eq!(same, staff);
    }

    #[test]
    fn an_unknown_cube_and_one_outside_the_view_get_one_answer() {
        let metadata = deployment();
        // `baskets` exists and lists only `auditor`; `ghost` does not exist.
        for (role, name) in [
            ("staff", "baskets"),
            ("staff", "ghost"),
            ("clerk", "order_lines"),
            ("guest", "order_lines"),
        ] {
            assert_eq!(
                cube_in_view(&metadata, role, name).map(|cube| cube.name.clone()),
                Err(format!("Cube '{name}' not found.")),
                "{name} as {role}"
            );
        }
        // An inherited role is admitted to the tools through its parent, and
        // is in a cube's view only when the cube lists it by its own name.
        let mut inherited = deployment();
        inherited.inherited_roles = serde_json::from_value(json!([
            { "role_name": "lead", "role_set": ["staff"] }
        ]))
        .expect("inherited roles");
        assert!(admits(&inherited, "lead"));
        assert_eq!(
            cube_in_view(&inherited, "lead", "order_lines").map(|cube| cube.name.clone()),
            Err("Cube 'order_lines' not found.".to_string())
        );
    }

    #[test]
    fn the_name_argument_is_a_name_before_it_is_looked_up() {
        assert_eq!(
            name_arg(&json!({ "name": "order_lines" })),
            Ok("order_lines")
        );
        assert_eq!(
            name_arg(&json!({})),
            Err("missing required argument 'name'".to_string())
        );
        assert_eq!(
            name_arg(&json!({ "name": null })),
            Err("missing required argument 'name'".to_string())
        );
        for bad in [
            json!(7),
            json!(["order_lines"]),
            json!({ "is": "x" }),
            json!(true),
        ] {
            assert_eq!(
                name_arg(&json!({ "name": bad })),
                Err("'name' must be a string".to_string()),
                "{bad}"
            );
        }
        let longest = "a".repeat(64);
        assert_eq!(name_arg(&json!({ "name": longest })), Ok(longest.as_str()));
        for bad in [
            "",
            " ",
            "order lines",
            "order-lines",
            "order.lines",
            "x' OR '1'='1",
            "заказы",
            "a\nb",
            &"a".repeat(65),
        ] {
            assert_eq!(
                name_arg(&json!({ "name": bad })),
                Err("'name' must match [A-Za-z0-9_]{1,64}".to_string()),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn initialize_names_the_metric_tools_in_one_step() {
        for name in METRIC_TOOL_NAMES {
            assert!(WORKFLOW_STEP.contains(&format!("`{name}`")), "{name}");
        }
        assert!(!WORKFLOW_STEP.contains('\n'));
    }
}
