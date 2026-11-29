//! The metric tools: the numbers a deployment declared, asked for by name.
//!
//! A deployment declares its numbers as cubes in `cubes.yaml` and publishes
//! the tools that serve them with the `metrics:` section of `mcp.yaml`, to the
//! roles that section names. `list_cubes` names the cubes a role may query,
//! `describe_cube` returns one of them whole — each measure, dimension and
//! time dimension with a readable rendering of its declaration and the type
//! the catalog gives it — and `query_cube` computes: measures, grouped by
//! dimensions and by a time dimension at a grain, filtered, ordered and cut to
//! a row cap.
//!
//! A role sees a cube when `metrics.permissions` admits the role and the cube
//! lists it by name ([`donat_metadata::cubes_in_view`]). A cube outside that
//! view is not redacted, it is absent: it is not listed, and asking for it by
//! name gets the answer a cube nobody declared gets.
//!
//! The first two tools read no row. What they return is what the deployment
//! declared, so — like the context tools, and unlike a tool that returns rows
//! — the readable result is in `content` as well as in `structuredContent`.
//!
//! `query_cube` is the one engine-owned tool that executes a statement, and it
//! writes none of it. Its arguments are parsed into a
//! [`donat_schema::MetricRequest`], held to the cube, and planned by
//! [`Planner::plan_metric`] into one IR root — under the caller's row filter,
//! tenant and grants, the way every other read is planned — which `sqlgen`
//! renders as one statement that builds the whole answer in the database.
//! Nothing here formats a value into SQL, touches a row, or returns the
//! statement. Its rows are what the database holds, so they are returned in
//! `structuredContent` only. And because it executes no GraphQL document, it
//! refuses every call while the query allowlist is on: the allowlist is never
//! bypassed, and there is no document of this tool's to put on it.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use donat_ir::RootField;
use donat_metadata::{Cube, CubeRows, METRIC_TOOL_NAMES, Metadata, QUERY_CUBE_ARGUMENTS};
use donat_schema::{
    DEFAULT_ROW_LIMIT, FilterOperator, FilterValue, MAX_ROW_LIMIT, METRIC_ROOT, MetricFilter,
    MetricOrderBy, MetricRequest, MetricTimeDimension, PlanError, Planner, Session, SortDirection,
    TIME_GRAINS, parse_time_grain,
};
use serde_json::{Map as JsonMap, Value as Json, json};

use super::{
    MCP_MAX_ORDER_BY_TERMS, MCP_MAX_SELECTION_FIELDS, context, error_structured_content_schema,
    tool_arguments, tool_err, tool_ok,
};
use crate::gql;
use crate::state::{Engine, SharedState};

/// The longest `time_dimension`, and the longest entry of `filters` and of
/// `order_by`, in bytes. Each is reflected in the refusal of one that does
/// not parse.
const MAX_SPEC_BYTES: usize = 512;

/// The largest offset: Postgres reads `OFFSET` as a `bigint`, and a larger one
/// would be refused by the database in its own words.
const MAX_OFFSET: u64 = i64::MAX as u64;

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
        json!({
            "name": "query_cube",
            "description": query_cube_description(),
            "annotations": annotations("Query Cube"),
            "inputSchema": object_schema(
                json!({
                    "cube": { "type": "string" },
                    "measures": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "maxItems": MCP_MAX_SELECTION_FIELDS
                    },
                    "dimensions": {
                        "type": "array",
                        "items": { "type": "string" },
                        "maxItems": MCP_MAX_SELECTION_FIELDS
                    },
                    "time_dimension": { "type": "string", "maxLength": MAX_SPEC_BYTES },
                    "filters": {
                        "type": "array",
                        "items": { "type": "string", "maxLength": MAX_SPEC_BYTES },
                        "maxItems": MCP_MAX_SELECTION_FIELDS
                    },
                    "order_by": {
                        "type": "array",
                        "items": { "type": "string", "maxLength": MAX_SPEC_BYTES },
                        "maxItems": MCP_MAX_ORDER_BY_TERMS
                    },
                    "limit": { "type": "integer", "minimum": 0 },
                    "offset": { "type": "integer", "minimum": 0, "maximum": MAX_OFFSET }
                }),
                &["cube", "measures"],
            ),
            // A refusal the planner or the database makes carries its error
            // body where a result would be.
            "outputSchema": {
                "type": "object",
                "oneOf": [
                    object_schema(
                        json!({
                            "columns": names,
                            "rows": {
                                "type": "array",
                                "items": { "type": "object", "additionalProperties": true }
                            },
                            "row_count": { "type": "integer" },
                            "truncated": { "type": "boolean" }
                        }),
                        &["columns", "rows", "row_count", "truncated"],
                    ),
                    error_structured_content_schema()
                ]
            }
        }),
    ];
    debug_assert!(
        defs.iter()
            .map(|def| def["name"].as_str())
            .eq(METRIC_TOOL_NAMES.iter().copied().map(Some)),
        "the metric tools are listed in the order the loader reserves their names in"
    );
    defs
}

/// What `tools/list` says `query_cube` does. The grains, the operators and the
/// row numbers in it are the ones the planner knows, so the sentence cannot
/// drift from what a call accepts.
fn query_cube_description() -> String {
    let (grains, last_grain) = TIME_GRAINS.split_at(TIME_GRAINS.len() - 1);
    let grains = format!(
        "{} or {}",
        grains
            .iter()
            .map(|grain| grain.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        last_grain[0].as_str()
    );
    let operators = operator_names();
    format!(
        "Run a structured cube (metric) query and return aggregated rows. `time_dimension` uses the format `name:granularity[:start,end]` (granularity: {grains}; the range is start-inclusive, end-exclusive, in the time dimension's zone); `filters` use `dim:op[:value]` (comma-separated values for `in`/`not_in`; operators: {operators}); `order_by` uses `member:direction` where direction is `asc` or `desc` and the member must be selected by the query. Pair it with `limit` to get a genuine top-N rather than an arbitrary one; a group with no value for the measure sorts last in either direction. Returns at most `limit` rows (default {DEFAULT_ROW_LIMIT}, at most {MAX_ROW_LIMIT}); `truncated` says whether more exist."
    )
}

/// Every filter operator, as a refusal and the tool's description list them.
fn operator_names() -> String {
    FilterOperator::ALL
        .iter()
        .map(|operator| operator.as_str())
        .collect::<Vec<_>>()
        .join(", ")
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

// ------------------------------------------------------------- query_cube

/// An argument that was given: absent and `null` are the same thing, since a
/// client may send every optional argument it knows.
fn given<'a>(args: &'a Json, key: &str) -> Option<&'a Json> {
    args.get(key).filter(|value| !value.is_null())
}

/// A list-of-strings argument as it was sent: at most `max` strings.
fn string_list<'a>(args: &'a Json, key: &str, max: usize) -> Result<Vec<&'a str>, String> {
    let Some(value) = given(args, key) else {
        return Ok(Vec::new());
    };
    let not_strings = || format!("'{key}' must be a list of strings");
    let items = value.as_array().ok_or_else(not_strings)?;
    if items.len() > max {
        return Err(format!("'{key}' must contain at most {max} entries"));
    }
    items
        .iter()
        .map(|item| item.as_str().ok_or_else(not_strings))
        .collect()
}

/// Refuse a list that names the same thing twice.
fn refuse_duplicates<T: PartialEq>(key: &str, entries: &[T]) -> Result<(), String> {
    let repeated = entries
        .iter()
        .enumerate()
        .any(|(index, entry)| entries[..index].contains(entry));
    if repeated {
        return Err(format!("'{key}' must not contain duplicate entries"));
    }
    Ok(())
}

/// The names a `measures` or `dimensions` argument holds: each string split
/// on commas, trimmed, blanks dropped — so `["revenue, units"]` and
/// `["revenue", "units"]` are one request. The bound and the duplicate check
/// are on the names, after splitting.
fn name_list(args: &Json, key: &str) -> Result<Vec<String>, String> {
    let names: Vec<String> = string_list(args, key, MCP_MAX_SELECTION_FIELDS)?
        .into_iter()
        .flat_map(|entry| entry.split(','))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    if names.len() > MCP_MAX_SELECTION_FIELDS {
        return Err(format!(
            "'{key}' must contain at most {MCP_MAX_SELECTION_FIELDS} entries"
        ));
    }
    refuse_duplicates(key, &names)?;
    Ok(names)
}

/// An integer argument, when it was given. It may be negative: which numbers
/// an argument takes is said in that argument's own words.
fn integer(args: &Json, key: &str) -> Result<Option<i128>, String> {
    let Some(value) = given(args, key) else {
        return Ok(None);
    };
    value
        .as_u64()
        .map(i128::from)
        .or_else(|| value.as_i64().map(i128::from))
        .map(Some)
        .ok_or_else(|| format!("'{key}' must be an integer"))
}

/// One `filters` entry, split: `dim:op[:value]`. The value is everything
/// after the second colon, so it may hold colons of its own; `in` and
/// `not_in` take theirs separated by commas, trimmed, blanks dropped.
///
/// The operator is still text here. Whether it is one is asked once every
/// argument has its shape.
fn parse_filter(spec: &str) -> Result<(&str, &str, Option<FilterValue>), String> {
    let mut parts = spec.splitn(3, ':');
    let dimension = parts.next().unwrap_or_default();
    let Some(operator) = parts.next() else {
        return Err(format!("filter expects 'dim:op[:value]', got '{spec}'"));
    };
    let takes_a_list = matches!(operator, "in" | "not_in");
    let value = match (parts.next(), takes_a_list) {
        (Some(raw), true) => {
            let values: Vec<String> = raw
                .split(',')
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect();
            if values.is_empty() {
                return Err(format!(
                    "filter with {operator} requires at least one value, got '{spec}'"
                ));
            }
            Some(FilterValue::Many(values))
        }
        (Some(raw), false) => Some(FilterValue::One(raw.to_string())),
        (None, true) => {
            return Err(format!(
                "filter with {operator} expects 'dim:{operator}:value1,value2,…', got '{spec}'"
            ));
        }
        (None, false) => None,
    };
    Ok((dimension, operator, value))
}

/// What a `time_dimension` argument splits into: the dimension, the grain as
/// it was written, and the range when one was given.
type TimeDimensionSpec<'a> = (&'a str, &'a str, Option<(String, String)>);

/// The `time_dimension` argument, split: `name:granularity[:start,end]`. The
/// range is everything after the second colon, so a bound may be a time of
/// day; it is exactly two bounds.
fn parse_time_dimension(spec: &str) -> Result<TimeDimensionSpec<'_>, String> {
    let mut parts = spec.splitn(3, ':');
    let name = parts.next().unwrap_or_default();
    let Some(granularity) = parts.next() else {
        return Err(format!(
            "time_dimension expects 'name:granularity[:start,end]', got '{spec}'"
        ));
    };
    let range = match parts.next() {
        None => None,
        Some(range) => {
            let bounds: Vec<&str> = range.split(',').map(str::trim).collect();
            let [start, end] = bounds[..] else {
                return Err(
                    "time_dimension dateRange must be 'start,end' (exactly two dates)".to_string(),
                );
            };
            Some((start.to_string(), end.to_string()))
        }
    };
    Ok((name, granularity, range))
}

/// The `order_by` argument, split: each string holds one `member:direction`
/// or several separated by commas. A blank between two commas is tolerated; a
/// string that holds no entry at all is refused, because dropping it would
/// hand back an order nobody asked for.
fn parse_order_by<'a>(specs: &[&'a str]) -> Result<Vec<(&'a str, &'a str)>, String> {
    let expects = |got: &str| format!("order_by expects 'member:direction', got '{got}'");
    let mut entries = Vec::new();
    for spec in specs {
        let items: Vec<&str> = spec
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .collect();
        if items.is_empty() {
            return Err(expects(spec));
        }
        for item in items {
            let parts: Vec<&str> = item.split(':').map(str::trim).collect();
            match parts[..] {
                [member, direction] if !member.is_empty() && !direction.is_empty() => {
                    entries.push((member, direction));
                }
                _ => return Err(expects(item)),
            }
        }
    }
    Ok(entries)
}

/// The request a call's arguments spell, or the sentence the call is refused
/// with. The first thing wrong answers, in this order: the shape of each
/// argument; that a cube and a measure are named; the limit and the offset;
/// the three string grammars; the words they use — a grain, an operator, a
/// direction; and that the cube's name is a name.
///
/// Nothing here knows a cube. Whether the request fits one is
/// [`Planner::validate_metric_request`]'s to say.
pub(super) fn parse_request(args: &Json) -> Result<MetricRequest, String> {
    // Shapes.
    let cube = match given(args, "cube") {
        None => "",
        Some(value) => value.as_str().ok_or("'cube' must be a string")?,
    };
    let measures = name_list(args, "measures")?;
    let dimensions = name_list(args, "dimensions")?;
    let time_dimension = match given(args, "time_dimension") {
        None => None,
        Some(value) => {
            let spec = value.as_str().ok_or("'time_dimension' must be a string")?;
            if spec.len() > MAX_SPEC_BYTES {
                return Err(format!(
                    "'time_dimension' must be at most {MAX_SPEC_BYTES} bytes"
                ));
            }
            // An empty string names no time dimension, as an absent one.
            (!spec.is_empty()).then_some(spec)
        }
    };
    let filters = string_list(args, "filters", MCP_MAX_SELECTION_FIELDS)?;
    if filters.iter().any(|spec| spec.len() > MAX_SPEC_BYTES) {
        return Err(format!(
            "'filters' entries must be at most {MAX_SPEC_BYTES} bytes"
        ));
    }
    refuse_duplicates("filters", &filters)?;
    let order_by = string_list(args, "order_by", MCP_MAX_ORDER_BY_TERMS)?;
    if order_by.iter().any(|spec| spec.len() > MAX_SPEC_BYTES) {
        return Err(format!(
            "'order_by' entries must be at most {MAX_SPEC_BYTES} bytes"
        ));
    }
    let ordered = order_by
        .iter()
        .flat_map(|spec| spec.split(','))
        .filter(|item| !item.trim().is_empty())
        .count();
    if ordered > MCP_MAX_ORDER_BY_TERMS {
        return Err(format!(
            "'order_by' must contain at most {MCP_MAX_ORDER_BY_TERMS} entries"
        ));
    }
    let limit = integer(args, "limit")?;
    let offset = integer(args, "offset")?;

    // Presence. Checked on the names that are left after splitting, so a
    // list of blanks is no measure.
    if cube.is_empty() || measures.is_empty() {
        return Err("query_cube requires 'cube' and at least one measure.".to_string());
    }

    // Limits.
    let non_negative = |name: &str, value: Option<i128>| match value {
        None => Ok(None),
        Some(value) => u64::try_from(value)
            .map(Some)
            .map_err(|_| format!("query_cube {name} must be non-negative, got {value}.")),
    };
    let limit = non_negative("limit", limit)?;
    let offset = non_negative("offset", offset)?;
    // A limit is capped by the planner; an offset is skipped as asked, so it
    // is held to what the statement can say.
    if let Some(offset) = offset.filter(|offset| *offset > MAX_OFFSET) {
        return Err(format!(
            "query_cube offset must be at most {MAX_OFFSET}, got {offset}."
        ));
    }

    // Grammar.
    let time_dimension = time_dimension.map(parse_time_dimension).transpose()?;
    let filters = filters
        .into_iter()
        .map(parse_filter)
        .collect::<Result<Vec<_>, _>>()?;
    let order_by = parse_order_by(&order_by)?;

    // Vocabulary.
    let time_dimension = time_dimension
        .map(|(dimension, granularity, date_range)| {
            let granularity = parse_time_grain(granularity).ok_or_else(|| {
                format!(
                    "Unknown granularity '{granularity}'. Expected one of: {}",
                    TIME_GRAINS
                        .iter()
                        .map(|grain| grain.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
            Ok::<_, String>(MetricTimeDimension {
                dimension: dimension.to_string(),
                granularity,
                date_range,
            })
        })
        .transpose()?;
    let filters = filters
        .into_iter()
        .map(|(dimension, operator, value)| {
            let operator = FilterOperator::parse(operator).ok_or_else(|| {
                format!(
                    "Unknown filter operator '{operator}'. Expected one of: {}",
                    operator_names()
                )
            })?;
            Ok(MetricFilter {
                dimension: dimension.to_string(),
                operator,
                value,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let order_by = order_by
        .into_iter()
        .map(|(member, direction)| {
            // Case matters, as it does for a grain and an operator.
            let direction = SortDirection::parse(direction).ok_or_else(|| {
                format!("Unknown order direction '{direction}'. Expected one of: asc, desc")
            })?;
            Ok(MetricOrderBy {
                member: member.to_string(),
                direction,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

    // The cube's name is a name before it is looked up or reflected.
    if !is_name(cube) {
        return Err("'cube' must match [A-Za-z0-9_]{1,64}".to_string());
    }

    Ok(MetricRequest {
        cube: cube.to_string(),
        measures,
        dimensions,
        time_dimension,
        filters,
        order_by,
        limit,
        offset,
    })
}

/// What `query_cube` would answer `role` if it were sent `arguments`, when
/// that is a refusal: everything a call is held to short of planning and
/// executing it. A worked example is a call an agent will send as written, so
/// each one is put through this when the engine compiles its state.
///
/// Nothing when the call would be planned — or when the cube's source was not
/// introspected, so there are no types to hold a value against. `donat
/// validate` reads one database; an example over another is proven at boot,
/// where every source is read.
pub(super) fn example_refusal(
    metadata: &Metadata,
    catalogs: &std::collections::HashMap<String, donat_catalog::Catalog>,
    arguments: &JsonMap<String, Json>,
    role: &str,
) -> Option<String> {
    if arguments
        .keys()
        .any(|key| !QUERY_CUBE_ARGUMENTS.contains(&key.as_str()))
    {
        return Some(super::unknown_name_error("unknown argument"));
    }
    let request = match parse_request(&Json::Object(arguments.clone())) {
        Ok(request) => request,
        Err(message) => return Some(message),
    };
    let cube = match cube_in_view(metadata, role, &request.cube) {
        Ok(cube) => cube,
        Err(message) => return Some(message),
    };
    let (source, _) = donat_metadata::cube_table(metadata, cube)?;
    let catalog = catalogs.get(&source.name)?;
    Planner::for_source(metadata, source, catalog)
        .validate_metric_request(cube, &request)
        .err()
}

/// A refusal in the shape a GraphQL error has, for the answers that are one:
/// the planner's, and the allowlist's.
fn errors_body(path: &str, code: &str, message: &str) -> Json {
    json!({
        "errors": [{
            "extensions": { "path": path, "code": code },
            "message": message,
        }]
    })
}

fn plan_refusal(error: PlanError) -> Json {
    let body = errors_body(&error.path, error.code, &error.message);
    tool_err(error.message, Some(body))
}

/// What `query_cube` answers: the keys of a row in order, the rows as the
/// database built them, how many there are, and whether the cap cut any off.
///
/// `metric` is the root's value, `{"rows": [...], "truncated": bool}`. The
/// rows are moved, never read: trimming to the cap and knowing whether there
/// were more both happened in the statement.
fn query_cube_result(columns: Vec<String>, mut metric: Json) -> Json {
    let rows = metric
        .get_mut("rows")
        .map(Json::take)
        .filter(Json::is_array)
        .unwrap_or_else(|| Json::Array(Vec::new()));
    let row_count = rows.as_array().map_or(0, Vec::len);
    let truncated = metric.get("truncated").and_then(Json::as_bool) == Some(true);
    json!({
        "columns": columns,
        "rows": rows,
        "row_count": row_count,
        "truncated": truncated,
    })
}

async fn query_cube(
    state: &SharedState,
    engine: &Engine,
    session: &Session,
    params: &Json,
) -> Json {
    // The allowlist admits listed GraphQL documents and nothing else. This
    // tool has no document, so while the allowlist is on it has no call that
    // could be admitted — whatever the arguments are.
    if state.allowlist_enabled {
        let message = "query is not allowed";
        return tool_err(
            message,
            Some(errors_body("$", "validation-failed", message)),
        );
    }
    let refused = |message: String| tool_err(message, None);
    let args = match tool_arguments(params, &QUERY_CUBE_ARGUMENTS) {
        Ok(args) => args,
        Err(message) => return refused(message),
    };
    let request = match parse_request(&args) {
        Ok(request) => request,
        Err(message) => return refused(message),
    };
    let metadata = &engine.metadata;
    let cube = match cube_in_view(metadata, &session.role, &request.cube) {
        Ok(cube) => cube,
        Err(message) => return refused(message),
    };
    let planner = match cube_planner(engine, cube) {
        Ok(planner) => planner,
        Err(error) => return plan_refusal(error),
    };
    if let Err(message) = planner.validate_metric_request(cube, &request) {
        return refused(message);
    }
    let root = match planner.plan_metric(&request, session) {
        Ok(root) => root,
        Err(error) => return plan_refusal(error),
    };
    let columns = match &root {
        RootField::Metric { query, .. } => query.columns(),
        _ => Vec::new(),
    };
    let runtime = donat_metadata::cube_table(metadata, cube)
        .and_then(|(source, _)| engine.runtimes.get(&source.name))
        .cloned();
    let Some(runtime) = runtime else {
        return plan_refusal(PlanError::new(
            "$",
            "unexpected",
            "the cube's source is not available",
        ));
    };
    // One root, one statement.
    match state.execute_runtime_query_json(runtime, &[root]).await {
        Ok(mut data) => {
            let metric = data
                .get_mut(METRIC_ROOT)
                .map(Json::take)
                .unwrap_or_default();
            tool_ok(query_cube_result(columns, metric))
        }
        Err(error) => {
            // A literal the database could not cast fails the statement before
            // a row is read. It is the request's value that was wrong, and the
            // caller is told so in the sentence a value this tool parses gets.
            let value_refusal = match &error {
                crate::state::QueryError::Postgres(error) => error
                    .as_db_error()
                    .filter(|db| refuses_a_value(db.code().code()))
                    .and_then(|db| planner.metric_value_refusal(cube, &request, db.message())),
                _ => None,
            };
            match value_refusal {
                Some(message) => refused(message),
                None => tool_err("query failed", Some(gql::query_error_json(error))),
            }
        }
    }
}

/// Whether a SQLSTATE is the database refusing a value: a data exception
/// (class 22 — invalid input syntax, a value out of range) or a domain's check
/// (23514), which is what casting a literal to a domain raises. A read
/// violates no other check.
fn refuses_a_value(sqlstate: &str) -> bool {
    sqlstate.starts_with("22") || sqlstate == "23514"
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
        _ => return Some(query_cube(state, &engine, session, params).await),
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
            enums: Default::default(),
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
            // A letter outside ASCII is not a letter of a name.
            "caf\u{e9}",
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

    fn parsed(arguments: Json) -> Result<MetricRequest, String> {
        parse_request(&arguments)
    }

    /// The smallest request, with `more` laid over it.
    fn request(more: Json) -> Json {
        let mut arguments = json!({ "cube": "order_lines", "measures": ["revenue"] });
        for (key, value) in more.as_object().expect("an object") {
            arguments[key] = value.clone();
        }
        arguments
    }

    fn refused(more: Json) -> String {
        parsed(request(more)).expect_err("the request is refused")
    }

    #[test]
    fn the_smallest_request_is_a_cube_and_a_measure() {
        assert_eq!(
            parsed(json!({ "cube": "order_lines", "measures": ["revenue"] })),
            Ok(MetricRequest {
                cube: "order_lines".to_string(),
                measures: vec!["revenue".to_string()],
                ..MetricRequest::default()
            })
        );
        // An optional argument sent as `null` is one that was not sent.
        assert_eq!(
            parsed(json!({
                "cube": "order_lines", "measures": ["revenue"], "dimensions": null,
                "time_dimension": null, "filters": null, "order_by": null,
                "limit": null, "offset": null
            })),
            parsed(json!({ "cube": "order_lines", "measures": ["revenue"] }))
        );
        // And an empty `time_dimension` names none.
        assert_eq!(
            parsed(request(json!({ "time_dimension": "" }))),
            parsed(request(json!({})))
        );
    }

    #[test]
    fn measures_split_on_commas_and_trim() {
        let request = parsed(json!({
            "cube": "order_lines",
            "measures": ["revenue, units", " line_count ", "", ",orders,"],
            "dimensions": ["status ,quantity"]
        }))
        .expect("the request parses");
        assert_eq!(
            request.measures,
            ["revenue", "units", "line_count", "orders"]
        );
        assert_eq!(request.dimensions, ["status", "quantity"]);
        // The same name twice is refused once the strings are split: it would
        // be the same key twice in every row.
        assert_eq!(
            parsed(json!({ "cube": "order_lines", "measures": ["revenue", "units,revenue"] })),
            Err("'measures' must not contain duplicate entries".to_string())
        );
        assert_eq!(
            refused(json!({ "dimensions": ["status", " status "] })),
            "'dimensions' must not contain duplicate entries"
        );
        // A list of blanks is no measure at all.
        for measures in [json!([]), json!([""]), json!([" , ", ","])] {
            assert_eq!(
                parsed(json!({ "cube": "order_lines", "measures": measures })),
                Err("query_cube requires 'cube' and at least one measure.".to_string()),
                "{measures}"
            );
        }
    }

    #[test]
    fn a_list_is_bounded_before_and_after_it_is_split() {
        let many = |count: usize| (0..count).map(|n| format!("m{n}")).collect::<Vec<_>>();
        assert!(parsed(json!({ "cube": "c", "measures": many(64) })).is_ok());
        assert_eq!(
            parsed(json!({ "cube": "c", "measures": many(65) })),
            Err("'measures' must contain at most 64 entries".to_string())
        );
        // Sixty-five names in one string are sixty-five names.
        assert_eq!(
            parsed(json!({ "cube": "c", "measures": [many(65).join(",")] })),
            Err("'measures' must contain at most 64 entries".to_string())
        );
        let orders = |count: usize| (0..count).map(|n| format!("m{n}:asc")).collect::<Vec<_>>();
        assert!(parsed(request(json!({ "order_by": orders(16) }))).is_ok());
        assert_eq!(
            refused(json!({ "order_by": orders(17) })),
            "'order_by' must contain at most 16 entries"
        );
        assert_eq!(
            refused(json!({ "order_by": [orders(17).join(",")] })),
            "'order_by' must contain at most 16 entries"
        );
        // A filter, and the time dimension, are reflected in a refusal: each
        // is at most 512 bytes. A list of names in one string may be longer.
        let long = "x".repeat(505);
        assert!(parsed(request(json!({ "filters": [format!("s:eq:{long}xx")] }))).is_ok());
        assert_eq!(
            refused(json!({ "filters": [format!("s:eq:{long}xxx")] })),
            "'filters' entries must be at most 512 bytes"
        );
        assert_eq!(
            refused(json!({ "time_dimension": format!("t:day:{long}xxx") })),
            "'time_dimension' must be at most 512 bytes"
        );
        // An order entry is reflected too, and held to the same bound.
        let member = "m".repeat(508);
        assert!(parsed(request(json!({ "order_by": [format!("{member}:asc")] }))).is_ok());
        assert_eq!(
            refused(json!({ "order_by": [format!("{member}x:asc")] })),
            "'order_by' entries must be at most 512 bytes"
        );
        let names = (0..64)
            .map(|n| format!("measure_{n:02}"))
            .collect::<Vec<_>>();
        assert!(names.join(",").len() > 512);
        assert!(parsed(json!({ "cube": "c", "measures": [names.join(",")] })).is_ok());
    }

    #[test]
    fn filter_value_may_contain_colons() {
        assert_eq!(
            parse_filter("ordered_at:gte:2024-01-15T10:30:00"),
            Ok((
                "ordered_at",
                "gte",
                Some(FilterValue::One("2024-01-15T10:30:00".to_string()))
            ))
        );
        assert_eq!(
            parse_filter("status:eq:a:b:c"),
            Ok(("status", "eq", Some(FilterValue::One("a:b:c".to_string()))))
        );
        // A scalar value is kept as it was written, spaces and commas too.
        assert_eq!(
            parse_filter("status:eq: on hold, then shipped "),
            Ok((
                "status",
                "eq",
                Some(FilterValue::One(" on hold, then shipped ".to_string()))
            ))
        );
        // An empty value is a value: the empty string.
        assert_eq!(
            parse_filter("status:eq:"),
            Ok(("status", "eq", Some(FilterValue::One(String::new()))))
        );
        // No value at all is for the operator to judge.
        assert_eq!(
            parse_filter("status:is_null"),
            Ok(("status", "is_null", None))
        );
        assert_eq!(parse_filter("status:eq"), Ok(("status", "eq", None)));
        for spec in ["status", ""] {
            assert_eq!(
                parse_filter(spec),
                Err(format!("filter expects 'dim:op[:value]', got '{spec}'"))
            );
        }
    }

    #[test]
    fn in_requires_at_least_one_value() {
        for operator in ["in", "not_in"] {
            assert_eq!(
                parse_filter(&format!("status:{operator}")),
                Err(format!(
                    "filter with {operator} expects 'dim:{operator}:value1,value2,…', got 'status:{operator}'"
                ))
            );
            for values in ["", ",", " , ,"] {
                let spec = format!("status:{operator}:{values}");
                assert_eq!(
                    parse_filter(&spec),
                    Err(format!(
                        "filter with {operator} requires at least one value, got '{spec}'"
                    ))
                );
            }
        }
    }

    #[test]
    fn in_values_are_trimmed_and_blanks_dropped() {
        assert_eq!(
            parse_filter("status:in: placed , shipped,,delivered ,"),
            Ok((
                "status",
                "in",
                Some(FilterValue::Many(vec![
                    "placed".to_string(),
                    "shipped".to_string(),
                    "delivered".to_string()
                ]))
            ))
        );
        assert_eq!(
            parse_filter("status:not_in:cancelled"),
            Ok((
                "status",
                "not_in",
                Some(FilterValue::Many(vec!["cancelled".to_string()]))
            ))
        );
        // Only `in` and `not_in` take a list: for any other operator a comma
        // is part of the value.
        assert_eq!(
            parse_filter("status:eq:placed,shipped"),
            Ok((
                "status",
                "eq",
                Some(FilterValue::One("placed,shipped".to_string()))
            ))
        );
    }

    #[test]
    fn time_dimension_range_needs_two_dates() {
        assert_eq!(
            parse_time_dimension("ordered_at:month"),
            Ok(("ordered_at", "month", None))
        );
        assert_eq!(
            parse_time_dimension("ordered_at:day:2024-01-01, 2024-02-01"),
            Ok((
                "ordered_at",
                "day",
                Some(("2024-01-01".to_string(), "2024-02-01".to_string()))
            ))
        );
        // A bound may be a time of day: the range is everything after the
        // second colon.
        assert_eq!(
            parse_time_dimension("ordered_at:hour:2024-01-01T08:00:00,2024-01-01T17:30:00"),
            Ok((
                "ordered_at",
                "hour",
                Some((
                    "2024-01-01T08:00:00".to_string(),
                    "2024-01-01T17:30:00".to_string()
                ))
            ))
        );
        for range in ["2024-01-01", "2024-01-01,2024-02-01,2024-03-01", ""] {
            assert_eq!(
                parse_time_dimension(&format!("ordered_at:day:{range}")),
                Err("time_dimension dateRange must be 'start,end' (exactly two dates)".to_string()),
                "{range:?}"
            );
        }
        assert_eq!(
            parse_time_dimension("ordered_at"),
            Err(
                "time_dimension expects 'name:granularity[:start,end]', got 'ordered_at'"
                    .to_string()
            )
        );
    }

    #[test]
    fn order_by_rejects_three_parts() {
        for spec in ["revenue:desc:first", "revenue", "revenue:", ":desc", ":"] {
            assert_eq!(
                parse_order_by(&[spec]),
                Err(format!("order_by expects 'member:direction', got '{spec}'")),
                "{spec:?}"
            );
        }
        // A string that holds no entry is refused, not dropped: dropping it
        // would hand back an order nobody asked for.
        for spec in ["", " ", ",", " , "] {
            assert_eq!(
                parse_order_by(&["revenue:desc", spec]),
                Err(format!("order_by expects 'member:direction', got '{spec}'")),
                "{spec:?}"
            );
        }
    }

    #[test]
    fn order_by_splits_on_commas() {
        assert_eq!(
            parse_order_by(&["revenue:desc, status:asc", " units : asc ,"]),
            Ok(vec![
                ("revenue", "desc"),
                ("status", "asc"),
                ("units", "asc")
            ])
        );
        // The one bad entry of a string is the one named.
        assert_eq!(
            parse_order_by(&["revenue:desc,status"]),
            Err("order_by expects 'member:direction', got 'status'".to_string())
        );
        let request = parsed(request(json!({ "order_by": ["revenue:desc,status:asc"] })))
            .expect("the request parses");
        assert_eq!(
            request.order_by,
            [
                MetricOrderBy {
                    member: "revenue".to_string(),
                    direction: SortDirection::Desc
                },
                MetricOrderBy {
                    member: "status".to_string(),
                    direction: SortDirection::Asc
                },
            ]
        );
    }

    #[test]
    fn direction_is_case_sensitive() {
        for direction in ["ASC", "Desc", "descending", "up"] {
            assert_eq!(
                refused(json!({ "order_by": [format!("revenue:{direction}")] })),
                format!("Unknown order direction '{direction}'. Expected one of: asc, desc")
            );
        }
        // So is a grain, and so is an operator.
        assert_eq!(
            refused(json!({ "time_dimension": "ordered_at:Month" })),
            "Unknown granularity 'Month'. Expected one of: year, quarter, month, week, day, hour, minute"
        );
        assert_eq!(
            refused(json!({ "filters": ["status:EQ:placed"] })),
            "Unknown filter operator 'EQ'. Expected one of: eq, neq, in, not_in, gt, gte, lt, lte, contains, starts_with, is_null, is_not_null"
        );
    }

    #[test]
    fn every_grain_and_operator_the_planner_knows_is_parsed() {
        for grain in TIME_GRAINS {
            let request = parsed(request(json!({
                "time_dimension": format!("ordered_at:{}", grain.as_str())
            })))
            .expect("a grain parses");
            assert_eq!(
                request.time_dimension,
                Some(MetricTimeDimension {
                    dimension: "ordered_at".to_string(),
                    granularity: grain,
                    date_range: None,
                })
            );
        }
        for operator in FilterOperator::ALL {
            let request = parsed(request(json!({
                "filters": [format!("status:{}:x", operator.as_str())]
            })))
            .expect("an operator parses");
            assert_eq!(request.filters[0].operator, operator);
            assert_eq!(request.filters[0].dimension, "status");
        }
        // The tool's description lists the same words.
        let description = query_cube_description();
        assert!(description.contains("year, quarter, month, week, day, hour or minute"));
        assert!(description.contains(&operator_names()));
        assert!(description.contains("default 1000, at most 10000"));
        // A top-N is never the groups that have no value for the measure.
        assert!(description.contains("sorts last in either direction"));
    }

    #[test]
    fn the_first_thing_wrong_answers() {
        // A shape before presence.
        assert_eq!(
            parsed(json!({ "measures": "revenue" })),
            Err("'measures' must be a list of strings".to_string())
        );
        assert_eq!(
            parsed(json!({ "limit": "ten" })),
            Err("'limit' must be an integer".to_string())
        );
        // Presence before a limit.
        assert_eq!(
            parsed(json!({ "cube": "order_lines", "limit": -1 })),
            Err("query_cube requires 'cube' and at least one measure.".to_string())
        );
        // A limit before a grammar, and the limit before the offset.
        assert_eq!(
            refused(json!({ "limit": -1, "offset": -2, "filters": ["status"] })),
            "query_cube limit must be non-negative, got -1."
        );
        assert_eq!(
            refused(json!({ "offset": -2, "filters": ["status"] })),
            "query_cube offset must be non-negative, got -2."
        );
        // A grammar before a vocabulary, whichever argument each is in.
        assert_eq!(
            refused(json!({ "time_dimension": "ordered_at:fortnight", "filters": ["status"] })),
            "filter expects 'dim:op[:value]', got 'status'"
        );
        assert_eq!(
            refused(json!({ "filters": ["status:like:x"], "order_by": ["revenue"] })),
            "order_by expects 'member:direction', got 'revenue'"
        );
        // A vocabulary before the cube's name.
        assert_eq!(
            parsed(
                json!({ "cube": "no such", "measures": ["revenue"], "order_by": ["revenue:up"] })
            ),
            Err("Unknown order direction 'up'. Expected one of: asc, desc".to_string())
        );
        assert_eq!(
            parsed(json!({ "cube": "no such", "measures": ["revenue"] })),
            Err("'cube' must match [A-Za-z0-9_]{1,64}".to_string())
        );
    }

    #[test]
    fn an_integer_is_an_integer() {
        assert_eq!(
            parsed(request(json!({ "limit": 0, "offset": 7 }))).map(|r| (r.limit, r.offset)),
            Ok((Some(0), Some(7)))
        );
        for bad in [
            json!(1.5),
            json!("10"),
            json!(true),
            json!([1]),
            json!(1e30),
        ] {
            assert_eq!(
                refused(json!({ "limit": bad })),
                "'limit' must be an integer",
                "{bad}"
            );
            assert_eq!(
                refused(json!({ "offset": bad })),
                "'offset' must be an integer",
                "{bad}"
            );
        }
        assert_eq!(
            refused(json!({ "limit": i64::MIN })),
            format!("query_cube limit must be non-negative, got {}.", i64::MIN)
        );
        // There is no ceiling on a limit as it is asked for — the planner
        // caps what is returned — and an offset is held only to what the
        // statement can say: Postgres reads it as a `bigint`.
        assert_eq!(
            parsed(request(json!({ "limit": u64::MAX, "offset": i64::MAX })))
                .map(|r| (r.limit, r.offset)),
            Ok((Some(u64::MAX), Some(i64::MAX as u64)))
        );
        for offset in [i64::MAX as u64 + 1, u64::MAX] {
            assert_eq!(
                refused(json!({ "offset": offset })),
                format!("query_cube offset must be at most 9223372036854775807, got {offset}.")
            );
        }
    }

    fn session(role: &str) -> Session {
        Session {
            role: role.to_string(),
            vars: HashMap::from([("x-donat-user-id".to_string(), "7".to_string())]),
            backend_request: false,
        }
    }

    /// The statement a request is planned and rendered into for `role`.
    fn statement(role: &str, arguments: Json) -> (donat_ir::MetricQuery, String) {
        let metadata = deployment();
        let catalogs = catalogs();
        let request = parsed(arguments).expect("the request parses");
        let cube = cube_in_view(&metadata, role, &request.cube).expect("the cube is in view");
        let (source, _) = donat_metadata::cube_table(&metadata, cube).expect("a tracked table");
        let planner = Planner::for_source(&metadata, source, &catalogs[&source.name]);
        planner
            .validate_metric_request(cube, &request)
            .expect("the cube accepts the request");
        let root = planner
            .plan_metric(&request, &session(role))
            .expect("the request plans");
        let sql = donat_sqlgen::operation_to_sql_opts(std::slice::from_ref(&root), false);
        let RootField::Metric { query, .. } = root else {
            panic!("a metric request plans into a metric root");
        };
        (query, sql)
    }

    #[test]
    fn limit_is_capped_at_ten_thousand() {
        let (query, sql) = statement("staff", request(json!({ "limit": 50_000 })));
        assert_eq!(query.limit, 10_000);
        // The statement asks for one row more than it returns, to know whether
        // there were more.
        assert!(sql.contains("LIMIT 10001 "), "{sql}");
        let (query, sql) = statement("staff", request(json!({})));
        assert_eq!(query.limit, 1_000);
        assert!(sql.contains("LIMIT 1001 "), "{sql}");
        let (query, _) = statement("staff", request(json!({ "limit": 10_000 })));
        assert_eq!(query.limit, 10_000);
        let (query, _) = statement("staff", request(json!({ "limit": 25, "offset": 50 })));
        assert_eq!((query.limit, query.offset), (25, 50));
    }

    #[test]
    fn zero_limit_probes_one_row() {
        // Zero is a limit, not "no limit": no row is returned, and one is
        // still asked for, so `truncated` says whether there is anything.
        let (query, sql) = statement("staff", request(json!({ "limit": 0 })));
        assert_eq!(query.limit, 0);
        assert!(sql.contains("LIMIT 1 "), "{sql}");
    }

    #[test]
    fn a_request_is_one_statement_and_carries_the_callers_bound() {
        let arguments = request(json!({
            "dimensions": ["status"],
            "time_dimension": "ordered_at:month:2024-01-01,2024-04-01",
            "filters": ["status:in:placed,shipped", "quantity:gte:2"],
            "order_by": ["revenue:desc"]
        }));
        let (query, sql) = statement("customer", arguments.clone());
        assert_eq!(query.columns(), ["ordered_at__month", "status", "revenue"]);
        // One statement: one `SELECT … AS root`, nothing after it.
        assert!(sql.starts_with("SELECT "), "{sql}");
        assert!(!sql.contains(';'), "{sql}");
        assert_eq!(sql.matches(" AS root").count(), 1, "{sql}");
        // A customer's lines are the lines of their own orders, and the
        // session's id is a literal in the statement the role's filter put
        // there — nothing in the request named it.
        assert!(sql.contains("'7'"), "{sql}");
        let (_, shared) = statement("staff", arguments);
        assert!(!shared.contains("'7'"), "{shared}");
    }

    #[test]
    fn a_value_reaches_the_statement_only_as_a_literal() {
        let hostile = "x' OR '1'='1";
        let (_, sql) = statement(
            "staff",
            request(json!({ "filters": [format!("status:eq:{hostile}")] })),
        );
        assert!(sql.contains("'x'' OR ''1''=''1'"), "{sql}");
        assert!(!sql.contains(hostile), "{sql}");
        // A pattern is the text itself: `%`, `_` and `\` are escaped before
        // the wildcard is added.
        let (_, sql) = statement(
            "staff",
            request(json!({ "filters": ["status:contains:50%_off"] })),
        );
        assert!(sql.contains(r"'%50\%\_off%'"), "{sql}");
    }

    #[test]
    fn the_result_moves_the_rows_and_counts_them() {
        let columns = vec!["status".to_string(), "revenue".to_string()];
        let rows = json!([
            { "status": "placed", "revenue": 420.0 },
            { "status": "shipped", "revenue": 90.0 }
        ]);
        let result = query_cube_result(columns.clone(), json!({ "rows": rows, "truncated": true }));
        assert_eq!(
            result,
            json!({
                "columns": ["status", "revenue"],
                "rows": rows,
                "row_count": 2,
                "truncated": true
            })
        );
        let keys: Vec<&str> = result
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["columns", "rows", "row_count", "truncated"]);
        // No group is an empty list, never a missing one.
        assert_eq!(
            query_cube_result(columns, json!({ "rows": [], "truncated": false })),
            json!({
                "columns": ["status", "revenue"], "rows": [], "row_count": 0, "truncated": false
            })
        );
    }

    #[test]
    fn a_plan_refusal_carries_the_error_body_a_graphql_request_gets() {
        let refusal = plan_refusal(PlanError::new(
            "$.tenant",
            "access-denied",
            "the session carries no tenant",
        ));
        assert_eq!(
            refusal,
            json!({
                "content": [{ "type": "text", "text": "the session carries no tenant" }],
                "isError": true,
                "structuredContent": { "errors": [{
                    "extensions": { "path": "$.tenant", "code": "access-denied" },
                    "message": "the session carries no tenant"
                }] }
            })
        );
    }

    #[test]
    fn a_value_refusal_is_a_data_exception_or_a_domain_check() {
        for sqlstate in ["22P02", "22003", "22007", "22008", "22023", "23514"] {
            assert!(refuses_a_value(sqlstate), "{sqlstate}");
        }
        // Anything else is not about a value, and stays `query failed`.
        for sqlstate in ["42P01", "42883", "57014", "53300", "23505", "XX000"] {
            assert!(!refuses_a_value(sqlstate), "{sqlstate}");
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
