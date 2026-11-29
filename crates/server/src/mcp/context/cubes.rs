//! The cubes one role may query, in words.
//!
//! A deployment that publishes the metric tools beside the context tools has
//! one more thing to tell an agent about its data: the numbers it declared. A
//! role's cubes are added to its schema text, one block each after the models
//! and the relationships, and to what `get_context` searches, as one sentence
//! per cube and per measure, dimension and time dimension.
//!
//! A cube is the role's to hear of when the role may query it: the `metrics:`
//! section admits the role and the cube lists it by name
//! ([`donat_metadata::cubes_in_view`]). The view a role is told about is
//! otherwise the tables its published tools touch, and a cube adds no table
//! to it — the cube's block names every member the role can ask for, and that
//! is all an agent needs to ask.
//!
//! What is printed about a member is its name, the type the catalog gives its
//! result, and its declaration made readable (`sum(line_total)`,
//! `order.status`). Nothing here reads a row, and nothing prints the role's
//! row filter or the tenant.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use std::collections::HashMap;

use donat_catalog::Catalog;
use donat_metadata::Metadata;
use donat_schema::Planner;

use super::schema_text::{ItemType, SchemaItem, name};

/// One cube of a role's view, as it is described.
#[derive(Debug)]
pub(super) struct CubeBlock {
    name: String,
    /// The name the cube's table goes by: what a model of it would be called.
    base: String,
    measures: Vec<Member>,
    dimensions: Vec<Member>,
    time_dimensions: Vec<Member>,
}

/// One measure, dimension or time dimension of a described cube.
#[derive(Debug)]
struct Member {
    name: String,
    /// The type of the member's result, from the catalog.
    data_type: String,
    /// The declaration as one readable line. Nothing executes it.
    expression: String,
}

fn member(member_name: &str, data_type: &str, expression: &str) -> Member {
    // A type and a column name come from the catalog, and a measure's filter
    // from the metadata: each is made one line of visible text, by the rule
    // every other name in the schema text is held to.
    Member {
        name: name(member_name),
        data_type: name(data_type),
        expression: name(expression),
    }
}

/// The cubes `role` may query, in name order, each with the types the catalog
/// gives its members.
///
/// A cube whose members cannot be resolved is left out. In a serving engine
/// there is none: a cube that reaches a column that is not there stops the
/// boot. `donat validate` reads one database and reports such a cube itself.
pub(super) fn cubes_of(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    role: &str,
) -> Vec<CubeBlock> {
    donat_metadata::cubes_in_view(metadata, role)
        .into_iter()
        .filter_map(|cube| {
            let (source, entry) = donat_metadata::cube_table(metadata, cube)?;
            let catalog = catalogs.get(&source.name)?;
            let types = Planner::for_source(metadata, source, catalog)
                .cube_types(cube)
                .ok()?;
            Some(CubeBlock {
                name: name(&cube.name),
                base: name(&donat_schema::table_base_name(entry)),
                measures: cube
                    .measures
                    .iter()
                    .zip(&types.measures)
                    .map(|(measure, data_type)| {
                        member(&measure.name, data_type, &measure.expression())
                    })
                    .collect(),
                dimensions: cube
                    .dimensions
                    .iter()
                    .zip(&types.dimensions)
                    .map(|(dimension, data_type)| {
                        member(&dimension.name, data_type, &dimension.column)
                    })
                    .collect(),
                time_dimensions: cube
                    .time_dimensions
                    .iter()
                    .zip(&types.time_dimensions)
                    .map(|(dimension, data_type)| {
                        member(&dimension.name, data_type, &dimension.column)
                    })
                    .collect(),
            })
        })
        .collect()
}

/// The schema text with the cubes described after it: every model and every
/// relationship, then every cube, each block followed by a blank line.
/// Without a cube the text is what it was.
pub(super) fn describe(mut text: String, cubes: &[CubeBlock]) -> String {
    if cubes.is_empty() {
        return text;
    }
    let mut lines: Vec<String> = Vec::new();
    for cube in cubes {
        describe_cube(cube, &mut lines);
    }
    // Every block before this one ended its last line; the blank line
    // between two blocks is the one the first of them is followed by.
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(&lines.join("\n"));
    text
}

/// One cube as a block of the schema text, followed by a blank line.
fn describe_cube(cube: &CubeBlock, lines: &mut Vec<String>) {
    lines.push(format!("### Cube: {} (base: {})", cube.name, cube.base));
    if !cube.measures.is_empty() {
        lines.push("  Measures:".to_string());
        for measure in &cube.measures {
            lines.push(format!(
                "    - {} ({}): {}",
                measure.name, measure.data_type, measure.expression
            ));
        }
    }
    if !cube.dimensions.is_empty() {
        lines.push("  Dimensions:".to_string());
        for dimension in &cube.dimensions {
            lines.push(describe_dimension(dimension));
        }
    }
    if !cube.time_dimensions.is_empty() {
        lines.push("  Time dimensions:".to_string());
        for dimension in &cube.time_dimensions {
            lines.push(describe_dimension(dimension));
        }
    }
    lines.push(String::new());
}

/// A dimension's line. Its declaration is left out when it is the column of
/// the dimension's own name: `status (text)` says everything
/// `status (text): status` would.
fn describe_dimension(dimension: &Member) -> String {
    let mut line = format!("    - {} ({})", dimension.name, dimension.data_type);
    if dimension.expression != dimension.name {
        line.push_str(&format!(": {}", dimension.expression));
    }
    line
}

/// The search items of a role's cubes, in the order the cubes are described.
pub(super) fn records(cubes: &[CubeBlock]) -> Vec<SchemaItem> {
    let mut items = Vec::new();
    for cube in cubes {
        cube_records(cube, &mut items);
    }
    items
}

/// One item for the cube and one for each of its members: each a sentence
/// that says what the thing is, for a question to be matched against.
fn cube_records(cube: &CubeBlock, items: &mut Vec<SchemaItem>) {
    items.push(cube_record(cube));
    for measure in &cube.measures {
        items.push(member_record(ItemType::Measure, "Measure", measure, cube));
    }
    for dimension in &cube.dimensions {
        items.push(member_record(
            ItemType::CubeDimension,
            "Dimension",
            dimension,
            cube,
        ));
    }
    for dimension in &cube.time_dimensions {
        items.push(member_record(
            ItemType::TimeDimension,
            "Time dimension",
            dimension,
            cube,
        ));
    }
}

fn cube_record(cube: &CubeBlock) -> SchemaItem {
    let names = |members: &[Member]| {
        members
            .iter()
            .map(|member| member.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = vec![format!("Cube '{}' over '{}'", cube.name, cube.base)];
    for (label, members) in [
        ("Measures", &cube.measures),
        ("Dimensions", &cube.dimensions),
        ("Time dimensions", &cube.time_dimensions),
    ] {
        if !members.is_empty() {
            parts.push(format!(". {label}: {}", names(members)));
        }
    }
    let text = parts.concat() + ".";

    SchemaItem {
        text,
        item_type: ItemType::Cube,
        // A cube belongs to the table it is over.
        model_name: cube.base.clone(),
        item_name: cube.name.clone(),
        data_type: String::new(),
        expression: String::new(),
        is_calculated: false,
    }
}

fn member_record(item_type: ItemType, kind: &str, member: &Member, cube: &CubeBlock) -> SchemaItem {
    let text = format!(
        "{kind} '{}' in cube '{}' ({}). Expression: {}.",
        member.name, cube.name, member.data_type, member.expression
    );

    SchemaItem {
        text,
        item_type,
        // A member belongs to its cube.
        model_name: cube.name.clone(),
        item_name: member.name.clone(),
        data_type: member.data_type.clone(),
        expression: member.expression.clone(),
        // A measure is computed from rows; a dimension is a column's value.
        is_calculated: item_type == ItemType::Measure,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use donat_catalog::{ColumnInfo, ForeignKey, RelationKind, TableInfo};
    use donat_metadata::KnowledgeExample;
    use serde_json::{Value as Json, json};

    use super::super::schema_text::{Context, get_context, search_schema};
    use super::super::{ContextCatalog, compile};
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

    /// `staff` reads every order and order line, may aggregate the lines, and
    /// is published a tool over orders. `customer` reads the lines of their
    /// own orders and is published no tool over a table. `clerk` is told the
    /// context and is in no cube; `guest` gets the metric tools and not the
    /// context tools.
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
                        "select_permissions": [
                            { "role": "staff", "permission": { "columns": "*", "filter": {} } },
                            { "role": "customer", "permission": { "columns": "*", "filter": own } },
                            { "role": "clerk", "permission": { "columns": ["id"], "filter": {} } }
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
                            { "role": "guest", "permission": {
                                "columns": "*", "filter": {}, "allow_aggregations": true
                            } }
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
                        { "name": "revenue", "aggregate": "sum", "column": "line_total" },
                        { "name": "line_count", "aggregate": "count" },
                        { "name": "big_lines", "aggregate": "count",
                          "filter": { "quantity": { "_gt": 1 } } },
                        { "name": "average_line",
                          "ratio": { "numerator": "revenue", "denominator": "line_count" } }
                    ],
                    "dimensions": [
                        { "name": "status", "column": "order.status" },
                        { "name": "quantity", "column": "quantity" }
                    ],
                    "time_dimensions": [
                        { "name": "ordered_at", "column": "order.created_at", "time_zone": "UTC" }
                    ],
                    "permissions": [
                        { "role": "staff", "rows": "shared" },
                        { "role": "customer", "rows": "own" },
                        { "role": "guest", "rows": "shared" }
                    ]
                },
                {
                    "name": "baskets",
                    "table": { "schema": "public", "name": "order_item" },
                    "measures": [{ "name": "units", "aggregate": "sum", "column": "quantity" }],
                    "permissions": [{ "role": "staff", "rows": "shared" }]
                }
            ],
            "mcp": {
                "table_tools": [{
                    "table": { "schema": "public", "name": "orders" },
                    "operations": [{
                        "operation": "query", "name": "orders_lookup",
                        "description": "Search orders.", "permissions": ["staff"]
                    }]
                }],
                "context": { "permissions": ["staff", "customer", "clerk"] },
                "metrics": { "permissions": ["staff", "customer", "guest"] }
            }
        }))
        .expect("metadata deserializes");
        metadata.mcp.mark_configured();
        metadata
    }

    fn compiled(metadata: &Metadata) -> ContextCatalog {
        compile(metadata, &catalogs()).expect("the deployment compiles")
    }

    fn problems(metadata: &Metadata) -> Vec<String> {
        compile(metadata, &catalogs()).expect_err("the deployment is refused")
    }

    fn schema_text(metadata: &Metadata, role: &str) -> String {
        compiled(metadata)
            .view(role)
            .expect("the role has a view")
            .schema_text
            .clone()
    }

    #[test]
    fn schema_text_with_cube() {
        insta::assert_snapshot!(schema_text(&deployment(), "staff"));
    }

    #[test]
    fn a_role_is_told_its_cubes_and_no_others() {
        let metadata = deployment();
        // `customer` reaches no table through a published tool, so its schema
        // is the one cube it may query: `baskets` lists only `staff`.
        let customer = schema_text(&metadata, "customer");
        assert!(
            customer.starts_with("### Cube: order_lines (base: order_item)\n"),
            "{customer}"
        );
        assert!(!customer.contains("baskets"), "{customer}");
        assert!(!customer.contains("### Model"), "{customer}");
        // `clerk` is told the context and no cube lists it; a cube that
        // exists is not named to it.
        assert_eq!(schema_text(&metadata, "clerk"), "");
        // `guest` may query the cube and is not told the context at all.
        assert!(compiled(&metadata).view("guest").is_none());
        // Cubes come after the models, in name order.
        let staff = schema_text(&metadata, "staff");
        let position = |needle: &str| staff.find(needle).unwrap_or_else(|| panic!("{needle}"));
        assert!(position("### Model: orders") < position("### Cube: baskets"));
        assert!(position("### Cube: baskets") < position("### Cube: order_lines"));
    }

    #[test]
    fn the_schema_text_is_the_same_without_a_metrics_section() {
        let mut metadata = deployment();
        let with = schema_text(&metadata, "staff");
        let cubes_at = with.find("### Cube:").expect("a cube block");
        metadata.mcp.metrics = None;
        metadata.cubes.clear();
        // What the role was told before cubes existed, byte for byte: the
        // cubes are added after it, behind the blank line that follows every
        // block.
        let without = schema_text(&metadata, "staff");
        assert_eq!(format!("{without}\n"), with[..cubes_at]);
        assert!(without.ends_with("NOT NULL\n"), "{without}");
        let catalog = compiled(&metadata);
        let view = catalog.view("staff").expect("a view");
        assert!(
            view.schema_items
                .iter()
                .all(|indexed| indexed.item.item_type.as_str() != "cube")
        );
    }

    #[test]
    fn a_dimension_named_for_its_column_says_so_once() {
        let text = schema_text(&deployment(), "customer");
        assert!(text.contains("    - quantity (int4)\n"), "{text}");
        assert!(
            text.contains("    - status (text): order.status\n"),
            "{text}"
        );
        // A measure always says what it computes.
        assert!(
            text.contains("    - line_count (int8): count(*)\n"),
            "{text}"
        );
    }

    #[test]
    fn a_cube_without_dimensions_has_no_empty_heading() {
        let text = schema_text(&deployment(), "staff");
        let baskets = text
            .split("### Cube: baskets (base: order_item)\n")
            .nth(1)
            .expect("the block")
            .split("\n\n")
            .next()
            .expect("the block's body");
        assert_eq!(baskets, "  Measures:\n    - units (int8): sum(quantity)");
    }

    fn items(metadata: &Metadata, role: &str) -> Vec<SchemaItem> {
        compiled(metadata)
            .view(role)
            .expect("the role has a view")
            .schema_items
            .iter()
            .map(|indexed| indexed.item.clone())
            .collect()
    }

    #[test]
    fn a_cube_is_four_kinds_of_search_item() {
        let found = items(&deployment(), "customer");
        let item = |kind: ItemType, name: &str| {
            found
                .iter()
                .find(|item| item.item_type == kind && item.item_name == name)
                .unwrap_or_else(|| panic!("no {} {name}", kind.as_str()))
                .clone()
        };
        assert_eq!(
            item(ItemType::Cube, "order_lines"),
            SchemaItem {
                text: "Cube 'order_lines' over 'order_item'. Measures: revenue, line_count, big_lines, average_line. Dimensions: status, quantity. Time dimensions: ordered_at.".to_string(),
                item_type: ItemType::Cube,
                model_name: "order_item".to_string(),
                item_name: "order_lines".to_string(),
                data_type: String::new(),
                expression: String::new(),
                is_calculated: false,
            }
        );
        assert_eq!(
            item(ItemType::Measure, "revenue"),
            SchemaItem {
                text: "Measure 'revenue' in cube 'order_lines' (numeric). Expression: sum(line_total)."
                    .to_string(),
                item_type: ItemType::Measure,
                model_name: "order_lines".to_string(),
                item_name: "revenue".to_string(),
                data_type: "numeric".to_string(),
                expression: "sum(line_total)".to_string(),
                is_calculated: true,
            }
        );
        assert_eq!(
            item(ItemType::Measure, "big_lines").text,
            "Measure 'big_lines' in cube 'order_lines' (int8). Expression: count(*) where {\"quantity\":{\"_gt\":1}}."
        );
        assert_eq!(
            item(ItemType::CubeDimension, "status"),
            SchemaItem {
                text: "Dimension 'status' in cube 'order_lines' (text). Expression: order.status."
                    .to_string(),
                item_type: ItemType::CubeDimension,
                model_name: "order_lines".to_string(),
                item_name: "status".to_string(),
                data_type: "text".to_string(),
                expression: "order.status".to_string(),
                is_calculated: false,
            }
        );
        assert_eq!(
            item(ItemType::TimeDimension, "ordered_at"),
            SchemaItem {
                text: "Time dimension 'ordered_at' in cube 'order_lines' (timestamptz). Expression: order.created_at."
                    .to_string(),
                item_type: ItemType::TimeDimension,
                model_name: "order_lines".to_string(),
                item_name: "ordered_at".to_string(),
                data_type: "timestamptz".to_string(),
                expression: "order.created_at".to_string(),
                is_calculated: false,
            }
        );
        // One for the cube and one a member: nothing else, for a role no
        // table tool is published to.
        assert_eq!(found.len(), 1 + 4 + 2 + 1);
    }

    #[test]
    fn get_context_search_finds_a_cube_by_what_it_measures() {
        let metadata = deployment();
        let catalog = compiled(&metadata);
        let view = catalog.view("staff").expect("a view");
        let names = |question: &str, kind: Option<ItemType>, model: Option<&str>| {
            search_schema(&view.schema_items, question, 20, kind, model)
                .into_iter()
                .map(|item| (item.item_type.as_str(), item.item_name.as_str()))
                .collect::<Vec<_>>()
        };
        // Each of the four kinds is a filter.
        let measures = names("revenue of order lines", Some(ItemType::Measure), None);
        assert!(measures.contains(&("measure", "revenue")), "{measures:?}");
        assert!(
            measures.iter().all(|(kind, _)| *kind == "measure"),
            "{measures:?}"
        );
        assert_eq!(
            names("order lines", Some(ItemType::Cube), None),
            [("cube", "order_lines"), ("cube", "baskets")]
        );
        assert_eq!(
            names("status", Some(ItemType::CubeDimension), None),
            [("cube_dimension", "status")]
        );
        assert_eq!(
            names("ordered", Some(ItemType::TimeDimension), None),
            [("time_dimension", "ordered_at")]
        );
        // A member belongs to its cube, and a cube to its table.
        assert!(
            names("units quantity", None, Some("baskets"))
                .iter()
                .all(|(kind, _)| *kind == "measure")
        );
        assert_eq!(
            names("cube", Some(ItemType::Cube), Some("order_item")).len(),
            2
        );
        // A small schema is served whole, cubes and all, and the filters are
        // not looked at.
        let Context::Full(text) = get_context(
            &view.schema_text,
            view.schema_whole,
            &view.schema_items,
            "revenue",
            5,
            Some(ItemType::Measure),
            None,
        ) else {
            panic!("a small schema is served whole");
        };
        assert!(text.contains("### Cube: order_lines"), "{text}");
    }

    #[test]
    fn search_never_returns_a_cube_outside_the_callers_view() {
        let metadata = deployment();
        let catalog = compiled(&metadata);
        // `baskets` lists only `staff`.
        let view = catalog.view("customer").expect("a view");
        for question in ["baskets", "units", "sum quantity"] {
            let found = search_schema(&view.schema_items, question, 20, None, None);
            assert!(
                found.iter().all(|item| !item.text.contains("baskets")),
                "{question}: {found:?}"
            );
        }
        let view = catalog.view("clerk").expect("a view");
        assert!(
            search_schema(&view.schema_items, "order lines revenue", 20, None, None).is_empty()
        );
    }

    #[test]
    fn every_kind_of_item_has_a_name_that_parses_back() {
        for name in ItemType::NAMES {
            assert_eq!(ItemType::parse(name).map(ItemType::as_str), Some(name));
        }
        assert_eq!(
            ItemType::NAMES,
            [
                "model",
                "column",
                "relationship",
                "cube",
                "measure",
                "cube_dimension",
                "time_dimension"
            ]
        );
        assert_eq!(ItemType::parse("metric"), None);
    }

    fn example(roles: &[&str], arguments: Json) -> KnowledgeExample {
        KnowledgeExample {
            id: "example:revenue".to_string(),
            path: std::path::PathBuf::from("knowledge/examples/revenue.md"),
            question: "What did the order lines earn each month?".to_string(),
            tool: "query_cube".to_string(),
            arguments: arguments
                .as_object()
                .expect("arguments are an object")
                .clone(),
            roles: roles.iter().map(|role| role.to_string()).collect(),
            tags: Vec::new(),
            source: None,
            notes: String::new(),
        }
    }

    fn with_example(roles: &[&str], arguments: Json) -> Metadata {
        let mut metadata = deployment();
        metadata.knowledge.examples.push(example(roles, arguments));
        metadata
    }

    fn served_examples(metadata: &Metadata, role: &str) -> usize {
        compiled(metadata)
            .view(role)
            .expect("the role has a view")
            .examples
            .len()
    }

    #[test]
    fn an_example_that_asks_a_cube_is_served_to_the_roles_it_names() {
        let metadata = with_example(
            &["staff", "customer"],
            json!({
                "cube": "order_lines",
                "measures": ["revenue", "line_count"],
                "dimensions": ["status"],
                "time_dimension": "ordered_at:month:2024-01-01,2025-01-01",
                "filters": ["quantity:gte:2", "status:in:placed,shipped"],
                "order_by": ["revenue:desc"],
                "limit": 12
            }),
        );
        assert_eq!(served_examples(&metadata, "staff"), 1);
        assert_eq!(served_examples(&metadata, "customer"), 1);
        // `clerk` is not named.
        assert_eq!(served_examples(&metadata, "clerk"), 0);
    }

    #[test]
    fn a_cube_example_is_refused_in_the_words_of_the_call() {
        let refused = |arguments: Json| problems(&with_example(&["staff"], arguments));
        let said = |message: &str| {
            vec![format!(
                "example:revenue: tool `query_cube` refuses these arguments for role `staff`: {message}"
            )]
        };
        let ask = |more: Json| {
            let mut arguments = json!({ "cube": "order_lines", "measures": ["revenue"] });
            for (key, value) in more.as_object().expect("an object") {
                arguments[key] = value.clone();
            }
            arguments
        };
        // A member the cube does not have.
        assert_eq!(
            refused(json!({ "cube": "order_lines", "measures": ["profit"] })),
            said("Unknown measure 'profit' in cube 'order_lines'")
        );
        assert_eq!(
            refused(ask(json!({ "dimensions": ["customer_id"] }))),
            said("Unknown dimension 'customer_id' in cube 'order_lines'")
        );
        // A string the grammar does not accept, and a word it does not have.
        assert_eq!(
            refused(ask(json!({ "filters": ["status"] }))),
            said("filter expects 'dim:op[:value]', got 'status'")
        );
        assert_eq!(
            refused(ask(json!({ "time_dimension": "ordered_at:fortnight" }))),
            said(
                "Unknown granularity 'fortnight'. Expected one of: year, quarter, month, week, day, hour, minute"
            )
        );
        // A value the dimension's type cannot hold.
        assert_eq!(
            refused(ask(json!({ "filters": ["quantity:gte:two"] }))),
            said("Filter value 'two' for dimension 'quantity' is not a valid integer")
        );
        // An order by something the request does not select.
        assert_eq!(
            refused(ask(json!({ "order_by": ["status:asc"] }))),
            said("Cannot order by member 'status': member is not selected by the query")
        );
        // An argument the tool does not take, a shape it does not accept.
        assert_eq!(
            refused(ask(json!({ "sql_only": true }))),
            said("unknown argument")
        );
        assert_eq!(
            refused(ask(json!({ "limit": -1 }))),
            said("query_cube limit must be non-negative, got -1.")
        );
        // A cube nobody declared.
        assert_eq!(
            refused(json!({ "cube": "ghost", "measures": ["revenue"] })),
            said("Cube 'ghost' not found.")
        );
    }

    #[test]
    fn a_cube_example_is_proven_for_every_role_it_names() {
        // `clerk` is told the context, and no cube lists it: an example that
        // names it would show it a call that is refused.
        let asks = json!({ "cube": "order_lines", "measures": ["revenue"] });
        assert_eq!(
            problems(&with_example(&["staff", "clerk", "staff"], asks.clone())),
            [
                "example:revenue: tool `query_cube` refuses these arguments for role `clerk`: Cube 'order_lines' not found."
            ]
        );
        // `baskets` lists `staff` and not `customer`.
        let baskets = json!({ "cube": "baskets", "measures": ["units"] });
        assert_eq!(
            problems(&with_example(&["staff", "customer"], baskets)),
            [
                "example:revenue: tool `query_cube` refuses these arguments for role `customer`: Cube 'baskets' not found."
            ]
        );
    }

    #[test]
    fn a_cube_example_is_withheld_from_an_inherited_role_the_cube_does_not_list() {
        // `lead` is `staff` and more. It is admitted to an example that names
        // `staff`, and to the metric tools; a cube lists roles by exact name,
        // so `lead` would be told the cube does not exist. It is not shown
        // the call.
        let mut metadata = with_example(
            &["staff"],
            json!({ "cube": "order_lines", "measures": ["revenue"] }),
        );
        metadata.inherited_roles = serde_json::from_value(json!([
            { "role_name": "lead", "role_set": ["staff"] }
        ]))
        .expect("inherited roles");
        assert_eq!(served_examples(&metadata, "staff"), 1);
        assert_eq!(served_examples(&metadata, "lead"), 0);
        // Listed by the cube under its own name, it is.
        metadata.cubes[0].permissions.push(
            serde_json::from_value(json!({ "role": "lead", "rows": "shared" }))
                .expect("a permission"),
        );
        assert_eq!(served_examples(&metadata, "lead"), 1);
    }

    #[test]
    fn a_cube_of_a_source_that_was_not_introspected_is_not_described_or_proven() {
        // `donat validate` reads one database. A cube whose source it did not
        // read has no types to print, and its examples are proven where every
        // source is introspected: at boot.
        let metadata = with_example(
            &["staff"],
            json!({ "cube": "order_lines", "measures": ["profit"] }),
        );
        let catalog = compile(&metadata, &HashMap::new()).expect("nothing to prove");
        let view = catalog.view("staff").expect("a view");
        assert!(
            !view.schema_text.contains("### Cube"),
            "{}",
            view.schema_text
        );
        assert_eq!(view.examples.len(), 1);
    }
}
