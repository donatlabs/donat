use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use donat_catalog::{Catalog, ColumnInfo, ForeignKey, RelationKind, TableInfo};
use donat_metadata::{KnowledgeAppliesTo, KnowledgeExample, KnowledgeRule, Metadata};
use serde_json::{Value as Json, json};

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

fn table(name: &str, columns: &[&str], foreign_keys: Vec<ForeignKey>) -> (String, TableInfo) {
    (
        format!("public.{name}"),
        TableInfo {
            schema: "public".to_string(),
            name: name.to_string(),
            relation_kind: RelationKind::Table,
            columns: columns.iter().map(|name| column(name, "text")).collect(),
            primary_key: vec!["id".to_string()],
            unique_keys: vec![],
            foreign_keys,
        },
    )
}

fn foreign_key(column: &str, referenced_table: &str) -> ForeignKey {
    ForeignKey {
        constraint_name: format!("{column}_fkey"),
        column_mapping: BTreeMap::from([(column.to_string(), "id".to_string())]),
        referenced_schema: "public".to_string(),
        referenced_table: referenced_table.to_string(),
    }
}

/// `pet` references `category`; `order_item` and `audit_log` stand alone.
fn catalogs() -> HashMap<String, Catalog> {
    let catalog = Catalog {
        enums: Default::default(),
        tables: BTreeMap::from([
            table("category", &["id", "name"], vec![]),
            table(
                "pet",
                &["id", "name", "status", "category_id", "price"],
                vec![foreign_key("category_id", "category")],
            ),
            table("order_item", &["id", "label"], vec![]),
            table("audit_log", &["id", "message", "actor"], vec![]),
        ]),
        functions: BTreeMap::new(),
    };
    HashMap::from([("default".to_string(), catalog)])
}

fn select(role: &str, columns: Json) -> Json {
    json!({ "role": role, "permission": { "columns": columns, "filter": {} } })
}

/// The deployment the tests start from.
///
/// `user` reads everything, `viewer` reads a pet's id and name with at most
/// five rows a query, `status_viewer` reads a pet's status, and `writer`
/// appends to the audit log and reads back only ids. `order_item` is readable
/// by `user` and published by no tool. The context is published to `user`,
/// `viewer` and `writer`.
fn deployment() -> Metadata {
    let mut metadata: Metadata = serde_json::from_value(json!({
        "version": 3,
        "sources": [{
            "name": "default",
            "kind": "postgres",
            "configuration": {},
            "tables": [
                {
                    "table": { "schema": "public", "name": "category" },
                    "array_relationships": [{
                        "name": "pets",
                        "using": { "foreign_key_constraint_on": {
                            "table": { "schema": "public", "name": "pet" },
                            "column": "category_id"
                        } }
                    }],
                    "select_permissions": [select("user", json!("*"))]
                },
                {
                    "table": { "schema": "public", "name": "pet" },
                    "object_relationships": [{
                        "name": "category",
                        "using": { "foreign_key_constraint_on": "category_id" }
                    }],
                    "select_permissions": [
                        select("user", json!("*")),
                        { "role": "viewer", "permission": {
                            "columns": ["name", "id"], "filter": {}, "limit": 5
                        } },
                        select("status_viewer", json!(["status"]))
                    ]
                },
                {
                    "table": { "schema": "public", "name": "order_item" },
                    "select_permissions": [select("user", json!("*"))]
                },
                {
                    "table": { "schema": "public", "name": "audit_log" },
                    "select_permissions": [select("writer", json!(["id"]))],
                    "insert_permissions": [{
                        "role": "writer",
                        "permission": { "columns": ["id", "message"], "check": {} }
                    }]
                }
            ]
        }],
        "query_collections": [{
            "name": "agent",
            "definition": { "queries": [
                {
                    "name": "AvailablePets",
                    "query": "query ($limit: Int) { pet(order_by: {id: asc}, limit: $limit) { id name } }"
                },
                {
                    "name": "PetsByCategory",
                    "query": "query ($category: String!, $ids: [Int!], $after: timestamptz, $page: Int = 1) { pet(where: {category: {name: {_eq: $category}}}) { id category { name } } }"
                }
            ] }
        }],
        "mcp": {
            "tools": [
                {
                    "name": "pets_available",
                    "description": "List available pets by id.",
                    "source": { "saved_query": { "collection": "agent", "query": "AvailablePets" } },
                    "permissions": ["user", "viewer"]
                },
                {
                    "name": "pets_by_category",
                    "description": "List the pets of one category.",
                    "source": { "saved_query": { "collection": "agent", "query": "PetsByCategory" } },
                    "permissions": ["user"]
                }
            ],
            "table_tools": [
                {
                    "table": { "schema": "public", "name": "pet" },
                    "operations": [
                        { "operation": "query", "name": "pets_lookup", "description": "Search pets.", "permissions": ["user"] },
                        { "operation": "query", "name": "pets_lookup_viewer", "description": "Search pets by name.", "permissions": ["viewer"] }
                    ]
                },
                {
                    "table": { "schema": "public", "name": "audit_log" },
                    "operations": [
                        { "operation": "insert", "name": "audit_append", "description": "Record an action.", "permissions": ["writer", "viewer"] }
                    ]
                }
            ],
            "context": { "permissions": ["user", "viewer", "writer"] }
        }
    }))
    .expect("metadata deserializes");
    metadata.mcp.mark_configured();
    metadata
}

fn rule(stem: &str, roles: &[&str], applies_to: KnowledgeAppliesTo) -> KnowledgeRule {
    KnowledgeRule {
        id: format!("rule:{stem}"),
        path: PathBuf::from(format!("knowledge/rules/{stem}.md")),
        description: format!("About {stem}."),
        roles: roles.iter().map(|role| role.to_string()).collect(),
        applies_to,
        body: format!("The {stem} rule."),
    }
}

fn applies_to(tools: &[&str], tables: &[&str], columns: &[&str]) -> KnowledgeAppliesTo {
    let owned = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    KnowledgeAppliesTo {
        tools: owned(tools),
        tables: owned(tables),
        columns: owned(columns),
    }
}

fn example(stem: &str, roles: &[&str], tool: &str, arguments: Json) -> KnowledgeExample {
    KnowledgeExample {
        id: format!("example:{stem}"),
        path: PathBuf::from(format!("knowledge/examples/{stem}.md")),
        question: format!("What about {stem}?"),
        tool: tool.to_string(),
        arguments: arguments
            .as_object()
            .expect("arguments are an object")
            .clone(),
        roles: roles.iter().map(|role| role.to_string()).collect(),
        tags: vec![],
        source: None,
        notes: String::new(),
    }
}

fn compiled(metadata: &Metadata) -> ContextCatalog {
    compile(metadata, &catalogs()).expect("the deployment compiles")
}

fn problems(metadata: &Metadata) -> Vec<String> {
    compile(metadata, &catalogs()).expect_err("the deployment must be refused")
}

/// The columns of one table in a role's view, write-only ones marked.
fn columns(catalog: &ContextCatalog, role: &str, table: &str) -> Vec<String> {
    catalog
        .view(role)
        .unwrap_or_else(|| panic!("role `{role}` has a view"))
        .tables
        .get(table)
        .unwrap_or_else(|| panic!("`{table}` is in the view of `{role}`"))
        .columns
        .iter()
        .map(|column| {
            if column.write_only {
                format!("{} [write only]", column.name)
            } else {
                column.name.clone()
            }
        })
        .collect()
}

fn tables(catalog: &ContextCatalog, role: &str) -> Vec<String> {
    catalog
        .view(role)
        .unwrap_or_else(|| panic!("role `{role}` has a view"))
        .tables
        .keys()
        .cloned()
        .collect()
}

#[test]
fn a_view_exists_for_each_role_the_context_is_published_to() {
    let catalog = compiled(&deployment());
    let roles: Vec<&str> = catalog.views().map(|view| view.role.as_str()).collect();
    // `status_viewer` holds a permission and is not in `context.permissions`.
    assert_eq!(roles, ["user", "viewer", "writer"]);
    assert!(catalog.view("status_viewer").is_none());
    assert!(catalog.view("nobody").is_none());

    let mut without_context = deployment();
    without_context.mcp.context = None;
    assert_eq!(compiled(&without_context).views().count(), 0);
}

#[test]
fn a_view_lists_the_tools_published_to_the_role_in_file_order() {
    let catalog = compiled(&deployment());
    let tools = |role: &str| catalog.view(role).expect("view").tools.clone();
    assert_eq!(
        tools("user"),
        ["pets_available", "pets_by_category", "pets_lookup"]
    );
    assert_eq!(
        tools("viewer"),
        ["pets_available", "pets_lookup_viewer", "audit_append"]
    );
    assert_eq!(tools("writer"), ["audit_append"]);
}

#[test]
fn unpublished_table_is_absent() {
    let catalog = compiled(&deployment());
    // `user` may select `order_item`; no tool published to it touches it.
    assert_eq!(tables(&catalog, "user"), ["category", "pet"]);
    // A tool published to a role that holds no permission on its table can
    // only refuse, and tells the role nothing about the table.
    assert_eq!(tables(&catalog, "viewer"), ["pet"]);
    assert_eq!(tables(&catalog, "writer"), ["audit_log"]);
}

#[test]
fn a_query_tool_shows_the_columns_the_role_selects_in_catalog_order() {
    let catalog = compiled(&deployment());
    assert_eq!(
        columns(&catalog, "user", "pet"),
        ["id", "name", "status", "category_id", "price"]
    );
    // The permission lists `name` before `id`; the database has the order.
    assert_eq!(columns(&catalog, "viewer", "pet"), ["id", "name"]);
    let pet = &catalog.view("viewer").expect("view").tables["pet"];
    assert_eq!(pet.name, "pet");
    assert_eq!(pet.source, "default");
    assert_eq!((pet.table.schema(), pet.table.name()), ("public", "pet"));
    assert!(pet.introspected);
}

#[test]
fn saved_query_walk_follows_relationships() {
    let catalog = compiled(&deployment());
    // `user` reaches `category` only through `PetsByCategory`, which selects
    // its name: the id is selectable and stays out of the view.
    assert_eq!(columns(&catalog, "user", "category"), ["name"]);

    // Without the table tool, `pet` is what the saved queries select on it.
    let mut metadata = deployment();
    metadata.mcp.table_tools.clear();
    let catalog = compiled(&metadata);
    assert_eq!(columns(&catalog, "user", "pet"), ["id", "name"]);
    assert_eq!(columns(&catalog, "viewer", "pet"), ["id", "name"]);
}

#[test]
fn saved_query_walk_reads_aggregates_fragments_and_array_relationships() {
    let mut metadata = deployment();
    metadata.mcp.table_tools.clear();
    metadata.query_collections[0].definition.queries[0].query = "
        query {
          category { ...parts }
          pet_aggregate { aggregate { count max { price } } nodes { status } }
        }
        fragment parts on category {
          id
          pets { name ... on pet { category_id } }
          pets_aggregate { aggregate { min { price } } }
        }
    "
    .to_string();
    metadata.query_collections[0].definition.queries[1].query =
        "{ unknown_root { id } __typename }".to_string();
    let catalog = compiled(&metadata);
    assert_eq!(columns(&catalog, "user", "category"), ["id"]);
    assert_eq!(
        columns(&catalog, "user", "pet"),
        ["name", "status", "category_id", "price"]
    );
    // `viewer` selects only id and name of a pet, and nothing of a category.
    assert_eq!(tables(&catalog, "viewer"), ["pet"]);
    assert_eq!(columns(&catalog, "viewer", "pet"), ["name"]);
}

#[test]
fn a_saved_mutation_touches_its_table() {
    let mut metadata = deployment();
    metadata.mcp.table_tools.clear();
    metadata.query_collections[0].definition.queries[0].query =
        "mutation ($message: String!) { insert_audit_log(objects: [{message: $message}]) { affected_rows returning { id actor } } }"
            .to_string();
    metadata.mcp.tools[0].permissions = vec!["writer".to_string(), "user".to_string()];
    let catalog = compiled(&metadata);
    // `writer` may read back the id; `actor` is not its to select.
    assert_eq!(columns(&catalog, "writer", "audit_log"), ["id"]);
    // `user` holds no permission on the audit log.
    assert_eq!(tables(&catalog, "user"), ["category", "pet"]);
}

#[test]
fn custom_root_fields_are_matched() {
    let mut metadata = deployment();
    metadata.mcp.table_tools.clear();
    metadata.sources[0].tables[1].configuration = Some(
        serde_json::from_value(json!({
            "custom_name": "animal",
            "custom_root_fields": { "select": "animals", "select_by_pk": "animal_by_id" },
            "custom_column_names": { "status": "availability" }
        }))
        .expect("table configuration deserializes"),
    );
    metadata.query_collections[0].definition.queries[0].query =
        "{ animals { id availability } animal_by_id(id: 1) { price } }".to_string();
    metadata.query_collections[0].definition.queries[1].query = "{ pet { name } }".to_string();
    let catalog = compiled(&metadata);
    // The table goes by its custom name, and a column by its catalog name.
    assert_eq!(tables(&catalog, "user"), ["animal"]);
    assert_eq!(
        columns(&catalog, "user", "animal"),
        ["id", "status", "price"]
    );
}

#[test]
fn a_write_tool_shows_what_the_role_writes_and_marks_what_it_cannot_read() {
    let catalog = compiled(&deployment());
    // `writer` inserts id and message and selects only id.
    assert_eq!(
        columns(&catalog, "writer", "audit_log"),
        ["id", "message [write only]"]
    );

    // An update tool shows what the role selects and what it may set.
    let mut metadata = deployment();
    metadata.sources[0].tables[3].update_permissions = serde_json::from_value(json!([{
        "role": "writer",
        "permission": { "columns": ["actor"], "filter": {} }
    }]))
    .expect("update permission deserializes");
    metadata.mcp.table_tools[1].operations[0].operation = McpTableOperationKind::Update;
    let catalog = compiled(&metadata);
    assert_eq!(
        columns(&catalog, "writer", "audit_log"),
        ["id", "actor [write only]"]
    );

    // A delete tool filters and returns what the role selects, and writes
    // nothing.
    metadata.sources[0].tables[3].delete_permissions = serde_json::from_value(json!([{
        "role": "writer",
        "permission": { "filter": {} }
    }]))
    .expect("delete permission deserializes");
    metadata.mcp.table_tools[1].operations[0].operation = McpTableOperationKind::Delete;
    let catalog = compiled(&metadata);
    assert_eq!(columns(&catalog, "writer", "audit_log"), ["id"]);
}

#[test]
fn an_inherited_role_sees_what_the_roles_under_it_are_published() {
    let mut metadata = deployment();
    metadata.inherited_roles = serde_json::from_value(json!([
        { "role_name": "clerk", "role_set": ["viewer", "status_viewer"] }
    ]))
    .expect("inherited roles deserialize");
    let catalog = compiled(&metadata);
    // `clerk` is admitted to the context through `viewer`, is published
    // `viewer`'s tools, and selects the union of the two roles' columns.
    let clerk = catalog.view("clerk").expect("an inherited role has a view");
    assert_eq!(
        clerk.tools,
        ["pets_available", "pets_lookup_viewer", "audit_append"]
    );
    assert_eq!(columns(&catalog, "clerk", "pet"), ["id", "name", "status"]);
}

#[test]
fn a_table_of_a_source_that_was_not_introspected_is_held_to_the_metadata() {
    // `donat validate` reads one database. A table of another source has no
    // catalog: its listed columns are known, a `*` cannot be expanded, and no
    // column of it is refused.
    let mut metadata = deployment();
    metadata.knowledge.rules = vec![rule(
        "anything",
        &["user", "viewer"],
        applies_to(&[], &["pet"], &["pet.anything_at_all"]),
    )];
    // An example on such a table is not built against columns nobody read.
    metadata.knowledge.examples = vec![example("lookup", &["user"], "pets_lookup", json!({}))];
    let catalog = compile(&metadata, &HashMap::new()).expect("nothing can be disproven");
    let pet = &catalog.view("viewer").expect("view").tables["pet"];
    assert!(!pet.introspected);
    assert_eq!(columns(&catalog, "viewer", "pet"), ["id", "name"]);
    assert_eq!(catalog.view("viewer").expect("view").rules, [0]);

    // A published table nothing tracks is another matter: the call can only
    // fail, and so does the example.
    metadata.sources[0].tables.remove(1);
    let unprovable = compile(&metadata, &catalogs()).expect_err("the tool has no table");
    assert_eq!(
        unprovable.last().map(String::as_str),
        Some(
            "example:lookup: tool `pets_lookup` refuses these arguments for role `user`: configured MCP table is not tracked"
        )
    );
}

#[test]
fn a_rule_is_refused_when_a_named_role_cannot_reach_what_it_applies_to() {
    let mut metadata = deployment();
    metadata.knowledge.rules = vec![
        rule(
            "order-items",
            &["user", "viewer", "user"],
            applies_to(&[], &["order_item", "pet"], &[]),
        ),
        rule(
            "status",
            &["user", "viewer"],
            applies_to(&[], &[], &["pet.status", "pet.colour", "category.id"]),
        ),
    ];
    assert_eq!(
        problems(&metadata),
        [
            "rule:order-items: applies_to.tables names `order_item`, which role `user` cannot reach through any tool published to it",
            "rule:order-items: applies_to.tables names `order_item`, which role `viewer` cannot reach through any tool published to it",
            "rule:status: applies_to.columns names `pet.status`, which role `viewer` cannot see through any tool published to it",
            "rule:status: applies_to.columns names `pet.colour`, which is not a column of `pet`",
            "rule:status: applies_to.columns names `category.id`, which role `user` cannot see through any tool published to it",
            "rule:status: applies_to.columns names `category.id`, which role `viewer` cannot see through any tool published to it",
        ]
    );

    // A column a role may only write is one its tools let it use.
    metadata.knowledge.rules = vec![rule(
        "audit",
        &["writer"],
        applies_to(&["audit_append"], &["audit_log"], &["audit_log.message"]),
    )];
    let catalog = compiled(&metadata);
    assert_eq!(catalog.view("writer").expect("view").rules, [0]);
}

#[test]
fn a_rule_is_served_to_the_roles_it_admits_and_only_where_all_of_it_is_visible() {
    let mut metadata = deployment();
    metadata.knowledge.rules = vec![
        rule(
            "everyone",
            &["user", "viewer", "writer"],
            applies_to(&[], &[], &[]),
        ),
        rule(
            "status",
            &["user"],
            applies_to(&["pets_lookup"], &["pet"], &["pet.status"]),
        ),
    ];
    metadata.knowledge.examples = vec![
        example(
            "available",
            &["user", "viewer"],
            "pets_available",
            json!({ "limit": 2 }),
        ),
        example(
            "lookup",
            &["user"],
            "pets_lookup",
            json!({ "columns": ["id"] }),
        ),
    ];
    let catalog = compiled(&metadata);
    let view = |role: &str| catalog.view(role).expect("view");
    assert_eq!(view("user").rules, [0, 1]);
    assert_eq!(view("viewer").rules, [0]);
    assert_eq!(view("writer").rules, [0]);
    assert_eq!(view("user").examples, [0, 1]);
    assert_eq!(view("viewer").examples, [0]);
    assert!(view("writer").examples.is_empty());
    let ids: Vec<&str> = view("user")
        .rules(&metadata)
        .map(|rule| rule.id.as_str())
        .collect();
    assert_eq!(ids, ["rule:everyone", "rule:status"]);
    let ids: Vec<&str> = view("viewer")
        .examples(&metadata)
        .map(|example| example.id.as_str())
        .collect();
    assert_eq!(ids, ["example:available"]);

    // Every reference has to be visible, not any one of them: `viewer`
    // reaches `pet` and is published `pets_lookup_viewer`, and still is not
    // served a rule that also names a column it cannot see.
    let catalogs = catalogs();
    let surface = Surface::new(&metadata, &catalogs);
    let mixed = rule(
        "mixed",
        &["viewer"],
        applies_to(
            &["pets_lookup_viewer"],
            &["pet"],
            &["pet.name", "pet.status"],
        ),
    );
    assert!(!surface.serves_rule(&mixed, view("viewer")));
    let visible = rule(
        "visible",
        &["viewer"],
        applies_to(&["pets_lookup_viewer"], &["pet"], &["pet.name"]),
    );
    assert!(surface.serves_rule(&visible, view("viewer")));
    // A tool that is not published to the role withholds the rule as well.
    let other_tool = rule(
        "other-tool",
        &["viewer"],
        applies_to(&["pets_lookup"], &[], &[]),
    );
    assert!(!surface.serves_rule(&other_tool, view("viewer")));

    // A rule about how numbers are asked for applies to `query_cube`, and
    // is served where `metrics:` publishes it.
    let numbers = rule(
        "numbers",
        &["viewer"],
        applies_to(&["query_cube"], &[], &[]),
    );
    assert!(!surface.serves_rule(&numbers, view("viewer")));
    let mut counting = metadata.clone();
    counting.mcp.metrics = Some(donat_metadata::McpMetrics {
        permissions: vec!["viewer".to_string()],
    });
    let surface = Surface::new(&counting, &catalogs);
    assert!(surface.serves_rule(&numbers, view("viewer")));
}

#[test]
fn instructions_render_each_rule_under_its_file_name() {
    let mut metadata = deployment();
    metadata.knowledge.rules = vec![
        rule(
            "pet-ids",
            &["user", "viewer"],
            applies_to(&[], &["pet"], &[]),
        ),
        rule(
            "status-meaning",
            &["user"],
            applies_to(&[], &[], &["pet.status"]),
        ),
    ];
    metadata.knowledge.rules[1].body = "First line.\n\nSecond paragraph.".to_string();
    let catalog = compiled(&metadata);
    assert_eq!(
        catalog.view("user").expect("view").instructions,
        "## rules/pet-ids.md\n\nAbout pet-ids.\n\nThe pet-ids rule.\n\n\
         ## rules/status-meaning.md\n\nAbout status-meaning.\n\nFirst line.\n\nSecond paragraph."
    );
    assert_eq!(
        catalog.view("viewer").expect("view").instructions,
        "## rules/pet-ids.md\n\nAbout pet-ids.\n\nThe pet-ids rule."
    );
    assert_eq!(catalog.view("writer").expect("view").instructions, "");
}

#[test]
fn instructions_at_the_ceiling_are_served_and_one_byte_more_is_refused() {
    let mut metadata = deployment();
    metadata.knowledge.rules = vec![rule("big", &["viewer"], applies_to(&[], &[], &[]))];
    let heading = "## rules/big.md\n\nAbout big.\n\n".len();
    metadata.knowledge.rules[0].body = "x".repeat(MAX_INSTRUCTIONS_BYTES - heading);
    let catalog = compiled(&metadata);
    assert_eq!(
        catalog.view("viewer").expect("view").instructions.len(),
        262_144
    );

    metadata.knowledge.rules[0].body.push('x');
    assert_eq!(
        problems(&metadata),
        [
            "the rules role `viewer` may read are 262145 bytes; get_instructions returns at most 262144"
        ]
    );
}

#[test]
fn a_table_tool_example_is_refused_in_the_words_of_the_call_path() {
    let refusal = |roles: &[&str], tool: &str, arguments: Json| {
        let mut metadata = deployment();
        metadata.knowledge.examples = vec![example("case", roles, tool, arguments)];
        compile(&metadata, &catalogs()).err().unwrap_or_default()
    };
    let hidden = json!({ "where": { "status": { "_eq": "available" } } });

    // `viewer` cannot select `status`; `user` can.
    assert_eq!(
        refusal(&["viewer"], "pets_lookup_viewer", hidden.clone()),
        [
            "example:case: tool `pets_lookup_viewer` refuses these arguments for role `viewer`: 'where' contains non-selectable column"
        ]
    );
    assert!(refusal(&["user"], "pets_lookup", hidden).is_empty());

    // The sentence after the colon is the one a live call is answered with.
    let params = json!({ "name": "pets_lookup_viewer", "arguments": { "limit": 6 } });
    let metadata = deployment();
    let live = crate::mcp::table_tool_gql(
        &metadata,
        &catalogs(),
        &metadata.mcp.table_tools[0].table,
        McpTableOperationKind::Query,
        &params,
        "viewer",
        false,
    )
    .expect_err("six rows are more than `viewer` may ask for");
    assert_eq!(live, "'limit' exceeds role select limit");
    assert_eq!(
        refusal(&["viewer"], "pets_lookup_viewer", json!({ "limit": 6 })),
        [format!(
            "example:case: tool `pets_lookup_viewer` refuses these arguments for role `viewer`: {live}"
        )]
    );
    assert!(refusal(&["viewer"], "pets_lookup_viewer", json!({ "limit": 5 })).is_empty());

    assert_eq!(
        refusal(
            &["user"],
            "pets_lookup",
            json!({ "where": { "status": { "_resembles": "sold" } } })
        ),
        [
            "example:case: tool `pets_lookup` refuses these arguments for role `user`: 'where' contains unknown operator"
        ]
    );
    assert_eq!(
        refusal(&["user"], "pets_lookup", json!({ "columns": ["colour"] })),
        [
            "example:case: tool `pets_lookup` refuses these arguments for role `user`: 'columns' contains unknown column"
        ]
    );
    assert_eq!(
        refusal(&["user"], "pets_lookup", json!({ "offset": 10 })),
        [
            "example:case: tool `pets_lookup` refuses these arguments for role `user`: 'offset' requires order_by for stable pagination"
        ]
    );

    // Each role the example names is proven, and each that fails is named.
    assert_eq!(
        refusal(
            &["writer", "viewer", "writer"],
            "audit_append",
            json!({ "objects": [{ "id": 1, "message": "created" }], "returning": ["id"] })
        ),
        [
            "example:case: tool `audit_append` refuses these arguments for role `viewer`: insert permission required on the table"
        ]
    );
    assert_eq!(
        refusal(
            &["writer"],
            "audit_append",
            json!({ "objects": [{ "actor": "rex" }] })
        ),
        [
            "example:case: tool `audit_append` refuses these arguments for role `writer`: 'objects' contains non-writable column"
        ]
    );
}

#[test]
fn a_saved_query_example_is_held_to_the_variables_it_declares() {
    let refusal = |tool: &str, arguments: Json| {
        let mut metadata = deployment();
        metadata.knowledge.examples = vec![example("case", &["user"], tool, arguments)];
        compile(&metadata, &catalogs()).err().unwrap_or_default()
    };

    assert!(refusal("pets_available", json!({})).is_empty());
    assert!(refusal("pets_available", json!({ "limit": 2 })).is_empty());
    assert!(refusal("pets_available", json!({ "limit": null })).is_empty());
    assert_eq!(
        refusal("pets_available", json!({ "limit": 2, "status": "sold" })),
        ["example:case: tool `pets_available` has no argument `status` (declared: limit)"]
    );
    assert_eq!(
        refusal("pets_available", json!({ "limit": "two" })),
        ["example:case: argument `limit` of tool `pets_available` must be an integer"]
    );
    assert_eq!(
        refusal("pets_available", json!({ "limit": 2.5 })),
        ["example:case: argument `limit` of tool `pets_available` must be an integer"]
    );

    // `$category: String!`, `$ids: [Int!]`, `$after: timestamptz`,
    // `$page: Int = 1`.
    assert!(refusal("pets_by_category", json!({ "category": "dog" })).is_empty());
    assert!(
        refusal(
            "pets_by_category",
            json!({ "category": "dog", "ids": [1, 2], "after": { "any": "shape" }, "page": 3 })
        )
        .is_empty()
    );
    assert_eq!(
        refusal("pets_by_category", json!({ "page": 2 })),
        ["example:case: tool `pets_by_category` requires argument `category`"]
    );
    assert_eq!(
        refusal("pets_by_category", json!({ "category": null })),
        ["example:case: argument `category` of tool `pets_by_category` must be a string"]
    );
    assert_eq!(
        refusal("pets_by_category", json!({ "category": "dog", "ids": 1 })),
        ["example:case: argument `ids` of tool `pets_by_category` must be a list of integers"]
    );
    assert_eq!(
        refusal(
            "pets_by_category",
            json!({ "category": "dog", "ids": [1, null] })
        ),
        ["example:case: argument `ids` of tool `pets_by_category` must be a list of integers"]
    );
    // Every problem of one example is reported, arguments first.
    assert_eq!(
        refusal(
            "pets_by_category",
            json!({ "categry": "dog", "page": true })
        ),
        [
            "example:case: tool `pets_by_category` has no argument `categry` (declared: category, ids, after, page)",
            "example:case: tool `pets_by_category` requires argument `category`",
            "example:case: argument `page` of tool `pets_by_category` must be an integer",
        ]
    );
}

#[test]
fn an_action_example_is_held_to_the_arguments_the_action_declares() {
    let refusal = |arguments: Json| {
        let mut metadata = deployment();
        metadata.actions = serde_json::from_value(json!([{
            "name": "reserve_pet",
            "definition": {
                "handler": "http://127.0.0.1:1/reserve",
                "arguments": [
                    { "name": "pet_id", "type": "ID!" },
                    { "name": "hold", "type": "Boolean" },
                    { "name": "weights", "type": "[Float!]!" },
                    { "name": "note", "type": "ReserveNote" }
                ],
                "output_type": "ReserveResult"
            },
            "permissions": [{ "role": "user" }]
        }]))
        .expect("action deserializes");
        metadata.mcp.tools[1].source = serde_json::from_value(json!({ "action": "reserve_pet" }))
            .expect("tool source deserializes");
        metadata.knowledge.examples =
            vec![example("case", &["user"], "pets_by_category", arguments)];
        compile(&metadata, &catalogs()).err().unwrap_or_default()
    };

    assert!(
        refusal(json!({ "pet_id": 7, "hold": true, "weights": [1, 2.5], "note": { "text": "x" } }))
            .is_empty()
    );
    assert!(refusal(json!({ "pet_id": "7", "weights": [] })).is_empty());
    assert_eq!(
        refusal(json!({ "pet_id": 7 })),
        ["example:case: tool `pets_by_category` requires argument `weights`"]
    );
    assert_eq!(
        refusal(json!({ "pet_id": true, "hold": "yes", "weights": ["heavy"], "colour": "red" })),
        [
            "example:case: tool `pets_by_category` has no argument `colour` (declared: pet_id, hold, weights, note)",
            "example:case: argument `pet_id` of tool `pets_by_category` must be a string or an integer",
            "example:case: argument `hold` of tool `pets_by_category` must be a boolean",
            "example:case: argument `weights` of tool `pets_by_category` must be a list of numbers",
        ]
    );
}

#[test]
fn a_tool_without_variables_declares_none() {
    let mut metadata = deployment();
    metadata.query_collections[0].definition.queries[0].query = "{ pet { id } }".to_string();
    metadata.knowledge.examples = vec![example(
        "case",
        &["user"],
        "pets_available",
        json!({ "limit": 2 }),
    )];
    assert_eq!(
        problems(&metadata),
        ["example:case: tool `pets_available` has no argument `limit` (declared: none)"]
    );
}

#[test]
fn every_problem_is_reported_at_once_rules_first() {
    let mut metadata = deployment();
    metadata.knowledge.rules = vec![rule(
        "order-items",
        &["user"],
        applies_to(&[], &["order_item"], &[]),
    )];
    metadata.knowledge.examples = vec![example(
        "available",
        &["user", "viewer"],
        "pets_available",
        json!({ "status": "sold" }),
    )];
    assert_eq!(
        problems(&metadata),
        [
            "rule:order-items: applies_to.tables names `order_item`, which role `user` cannot reach through any tool published to it",
            "example:available: tool `pets_available` has no argument `status` (declared: limit)",
        ]
    );
}

#[test]
fn an_engine_snapshot_is_refused_with_every_unprovable_file() {
    let mut metadata = deployment();
    metadata.knowledge.rules = vec![rule(
        "order-items",
        &["user"],
        applies_to(&[], &["order_item"], &[]),
    )];
    metadata.knowledge.examples = vec![example(
        "hidden",
        &["viewer"],
        "pets_lookup_viewer",
        json!({ "where": { "status": { "_eq": "available" } } }),
    )];
    let error = match crate::state::compile_pure_engine_candidate(
        &metadata,
        &catalogs(),
        &crate::connectors::ConnectorRegistry::empty(),
        true,
    ) {
        Ok(_) => panic!("a snapshot with unprovable knowledge must not compile"),
        Err(error) => error,
    };
    assert_eq!(error.path, "$.knowledge");
    assert_eq!(error.code, "validation-failed");
    assert_eq!(
        error.message,
        "rule:order-items: applies_to.tables names `order_item`, which role `user` cannot reach through any tool published to it\n\
         example:hidden: tool `pets_lookup_viewer` refuses these arguments for role `viewer`: 'where' contains non-selectable column"
    );

    // The same deployment with knowledge every named role can reach compiles.
    metadata.knowledge.rules[0].applies_to = applies_to(&[], &["pet"], &[]);
    metadata.knowledge.examples[0].arguments = json!({ "where": { "name": { "_eq": "Rex" } } })
        .as_object()
        .expect("an object")
        .clone();
    assert!(
        crate::state::compile_pure_engine_candidate(
            &metadata,
            &catalogs(),
            &crate::connectors::ConnectorRegistry::empty(),
            true,
        )
        .is_ok()
    );
}

#[test]
fn a_published_table_tool_accepts_exactly_the_arguments_its_schema_lists() {
    // The loader checks an example's argument names against these lists, and
    // a live call is checked against the same ones; the input schema a client
    // is shown must agree with both.
    for operation in [
        McpTableOperationKind::Query,
        McpTableOperationKind::Insert,
        McpTableOperationKind::Update,
        McpTableOperationKind::Delete,
    ] {
        let schema = crate::mcp::table_tool_input_schema(operation, false);
        let listed: Vec<&str> = schema["properties"]
            .as_object()
            .expect("properties")
            .keys()
            .map(String::as_str)
            .collect();
        let mut accepted = operation.accepted_arguments().to_vec();
        accepted.sort_unstable();
        let mut sorted = listed.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, accepted, "{operation:?}");
        let required: Vec<&str> = schema
            .get("required")
            .and_then(Json::as_array)
            .map(|names| names.iter().filter_map(Json::as_str).collect())
            .unwrap_or_default();
        assert_eq!(required, operation.required_arguments(), "{operation:?}");
    }
}

// ------------------------------------------------------------ the schema text

/// The catalog with the types, nullability and keys a real database reports:
/// integer ids, a pet's optional status, category and price.
fn typed_catalogs() -> HashMap<String, Catalog> {
    let mut catalogs = catalogs();
    let catalog = catalogs.get_mut("default").expect("the default source");
    for info in catalog.tables.values_mut() {
        for column in &mut info.columns {
            match column.name.as_str() {
                "id" | "category_id" => column.pg_type = "int4".to_string(),
                "price" => column.pg_type = "numeric".to_string(),
                _ => {}
            }
            column.nullable = matches!(
                column.name.as_str(),
                "status" | "category_id" | "price" | "actor"
            );
        }
    }
    catalogs
}

/// The deployment with what an analyst writes for an agent to read: a comment
/// on two tables and on two columns, and a saved query that reads a category's
/// id as well as its name.
fn described() -> Metadata {
    let mut metadata = deployment();
    let tables = &mut metadata.sources[0].tables;
    tables[0].configuration = serde_json::from_value(json!({ "comment": "A kind of pet" }))
        .expect("configuration deserializes");
    tables[1].configuration = serde_json::from_value(json!({
        "comment": "A pet in the shop's inventory",
        "column_config": {
            "name": { "comment": "The name on the tag" },
            "status": { "comment": "available, pending or sold" }
        }
    }))
    .expect("configuration deserializes");
    metadata.query_collections[0].definition.queries[1].query =
        "query ($category: String!) { pet(where: {category: {name: {_eq: $category}}}) { id category { id name } } }"
            .to_string();
    metadata
}

fn schema_text(metadata: &Metadata, catalogs: &HashMap<String, Catalog>, role: &str) -> String {
    compile(metadata, catalogs)
        .expect("the deployment compiles")
        .view(role)
        .unwrap_or_else(|| panic!("role `{role}` has a view"))
        .schema_text
        .clone()
}

#[test]
fn schema_text_user() {
    insta::assert_snapshot!(schema_text(&described(), &typed_catalogs(), "user"));
}

#[test]
fn schema_text_viewer() {
    insta::assert_snapshot!(schema_text(&described(), &typed_catalogs(), "viewer"));
}

#[test]
fn schema_text_marks_a_column_the_role_writes_and_cannot_read() {
    // `writer` appends to the audit log and reads back only ids. `actor` is a
    // column it neither reads nor writes, and is absent.
    assert_eq!(
        schema_text(&described(), &typed_catalogs(), "writer"),
        "\
### Model: audit_log
  Primary key: id
  Columns:
    - id (int4) NOT NULL PRIMARY KEY
    - message (text) NOT NULL [write only]
"
    );
}

#[test]
fn a_comment_is_rendered_as_one_line_of_visible_text() {
    // A comment is not held to the check a knowledge file passes at load —
    // exported metadata with a comment of several lines must keep loading —
    // so what a comment may do to the text is decided where it is rendered: a
    // line break, a tab and a right-to-left override in each kind of comment.
    let mut metadata = described();
    let pet = &mut metadata.sources[0].tables[1];
    pet.configuration = serde_json::from_value(json!({
        "comment": "A pet in the\nshop's\tinventory\u{202e}",
        "column_config": {
            "name": { "comment": "  The name\r\n\ton the \u{202e}tag\u{7}  " },
            "status": { "comment": "\n\t\u{202e}" }
        }
    }))
    .expect("configuration deserializes");
    pet.object_relationships[0].comment = Some("The kind\n\tof \u{202e}pet".to_string());

    let catalog = compile(&metadata, &typed_catalogs()).expect("the deployment compiles");
    let view = catalog.view("user").expect("`user` has a view");
    let text = &view.schema_text;
    for line in [
        "### Model: pet — A pet in the shop's inventory\n",
        "    - name (text) — The name on the tag NOT NULL\n",
        // A comment with nothing to show is no description.
        "    - status (text)\n",
        "    - category (object) — The kind of pet [relationship: pet_category]\n",
    ] {
        assert!(text.contains(line), "{line:?} is not in:\n{text}");
    }
    // The comments added no line and hid no character.
    assert_eq!(
        text.lines().count(),
        schema_text(&described(), &typed_catalogs(), "user")
            .lines()
            .count(),
        "{text}"
    );
    let hidden = |ch: char| ch != '\n' && (ch.is_control() || ch == '\u{202e}');
    assert!(!text.chars().any(hidden), "{text:?}");

    // The sentences `get_context` searches are cut from the same schema.
    let sentences: Vec<String> = view
        .schema_items
        .iter()
        .map(|indexed| indexed.item.text.clone())
        .collect();
    for sentence in [
        "Column 'name' (text) in model 'pet': The name on the tag. Constraints: NOT NULL.",
        "Column 'status' (text) in model 'pet'.",
        "Column 'category' (object) in model 'pet': The kind of pet. Relationship: pet_category.",
    ] {
        assert!(
            sentences.iter().any(|text| text == sentence),
            "{sentence:?} is not in {sentences:#?}"
        );
    }
}

#[test]
fn relationship_to_invisible_table_is_omitted() {
    // `pet` has a relationship to `category`, and no tool published to
    // `viewer` touches `category`: neither the field nor the relationship is
    // told, so the table is not named.
    let text = schema_text(&described(), &typed_catalogs(), "viewer");
    assert!(!text.contains("category"), "{text}");
    assert!(!text.contains("Relationship"), "{text}");

    // `user` reaches both, and is told the relationship from each side.
    let text = schema_text(&described(), &typed_catalogs(), "user");
    assert!(
        text.contains("    - category (object) [relationship: pet_category]\n"),
        "{text}"
    );
    assert!(
        text.contains("    - pets (array) [relationship: category_pets]\n"),
        "{text}"
    );

    // A table the role may select and no tool touches is in no relationship
    // either: `order_item` gains one to `pet` and stays out of the text.
    let mut metadata = described();
    metadata.sources[0].tables[1].array_relationships = serde_json::from_value(json!([{
        "name": "items",
        "using": { "manual_configuration": {
            "remote_table": { "schema": "public", "name": "order_item" },
            "column_mapping": { "id": "id" }
        } }
    }]))
    .expect("relationship deserializes");
    let text = schema_text(&metadata, &typed_catalogs(), "user");
    assert!(!text.contains("order_item"), "{text}");
    assert!(!text.contains("items"), "{text}");
}

#[test]
fn primary_key_line_needs_every_key_column_visible() {
    // `user` reaches `category` through a saved query that reads its name:
    // the key column is outside the view, so no key is named.
    let text = schema_text(&deployment(), &typed_catalogs(), "user");
    assert!(
        text.starts_with("### Model: category\n  Columns:\n    - name (text) NOT NULL\n"),
        "{text}"
    );
    assert!(
        text.contains("### Model: pet\n  Primary key: id\n"),
        "{text}"
    );

    // A key of two columns of which the role sees one is not half-told: no
    // line, and the visible column is not marked as a key by itself.
    let mut catalogs = typed_catalogs();
    catalogs
        .get_mut("default")
        .expect("the default source")
        .tables
        .get_mut("public.pet")
        .expect("pet")
        .primary_key = vec!["id".to_string(), "status".to_string()];
    assert_eq!(
        schema_text(&deployment(), &catalogs, "viewer"),
        "### Model: pet\n  Columns:\n    - id (int4) NOT NULL\n    - name (text) NOT NULL\n"
    );
    // The role that sees both columns is told the whole key.
    let text = schema_text(&deployment(), &catalogs, "user");
    assert!(
        text.contains("### Model: pet\n  Primary key: id, status\n"),
        "{text}"
    );
    assert!(text.contains("    - status (text) PRIMARY KEY\n"), "{text}");
}

#[test]
fn a_join_is_told_only_when_the_role_sees_both_of_its_columns() {
    // `category.id` is outside the view of `user` here, and a condition names
    // its columns: the relationship is told, what it joins on is not.
    let text = schema_text(&deployment(), &typed_catalogs(), "user");
    assert!(
        text.contains("### Relationship: pet_category\n  pet → category (many_to_one)\n"),
        "{text}"
    );
    assert!(!text.contains("Condition"), "{text}");
    assert!(!text.contains("category.id"), "{text}");

    // Once a published tool reads the column, the join is told from both
    // sides, each with its own table first.
    let text = schema_text(&described(), &typed_catalogs(), "user");
    assert!(
        text.contains(
            "### Relationship: category_pets\n  category → pet (one_to_many)\n  Condition: category.id = pet.category_id\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "### Relationship: pet_category\n  pet → category (many_to_one)\n  Condition: pet.category_id = category.id\n"
        ),
        "{text}"
    );
}

#[test]
fn a_manual_relationship_joins_on_the_columns_it_maps() {
    let mut metadata = described();
    metadata.sources[0].tables[1].object_relationships.push(
        serde_json::from_value(json!({
            "name": "kind",
            "comment": "The category the pet is filed under",
            "using": { "manual_configuration": {
                "remote_table": { "schema": "public", "name": "category" },
                "column_mapping": { "category_id": "id", "name": "name" }
            } }
        }))
        .expect("relationship deserializes"),
    );
    let text = schema_text(&metadata, &typed_catalogs(), "user");
    assert!(
        text.contains(
            "    - kind (object) — The category the pet is filed under [relationship: pet_kind]\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "### Relationship: pet_kind\n  pet → category (many_to_one)\n  Condition: pet.category_id = category.id AND pet.name = category.name\n"
        ),
        "{text}"
    );
}

#[test]
fn a_table_whose_database_was_not_read_has_no_types_and_no_key() {
    // `donat validate` reads one database; a table of any other source is
    // known by what the metadata names.
    assert_eq!(
        schema_text(&described(), &HashMap::new(), "viewer"),
        "\
### Model: pet — A pet in the shop's inventory
  Columns:
    - id (?)
    - name (?) — The name on the tag
"
    );
}

#[test]
fn a_role_no_tool_reaches_a_table_for_has_an_empty_schema() {
    let mut metadata = deployment();
    metadata.mcp.tools.clear();
    metadata.mcp.table_tools.clear();
    let catalog = compiled(&metadata);
    let view = catalog
        .view("user")
        .expect("the context is still published");
    assert_eq!(view.schema_text, "");
    assert!(view.schema_items.is_empty());
}

// ---------------------------------------------------------------- the tools

/// Call a context tool as `role` against the compiled deployment.
fn tool_call(metadata: &Metadata, role: &str, name: &str, arguments: Json) -> Option<Json> {
    let catalog = compile(metadata, &typed_catalogs()).expect("the deployment compiles");
    call(
        &catalog,
        role,
        name,
        &json!({ "name": name, "arguments": arguments }),
    )
}

/// The structured result of a context tool call that must succeed.
fn answer(metadata: &Metadata, role: &str, name: &str, arguments: Json) -> Json {
    let result = tool_call(metadata, role, name, arguments).expect("a context tool answers");
    assert_eq!(result["isError"], json!(false), "{result}");
    let text = result["content"][0]["text"].as_str().expect("text");
    assert_eq!(
        serde_json::from_str::<Json>(text).expect("the text is JSON"),
        result["structuredContent"]
    );
    result["structuredContent"].clone()
}

/// The message of a context tool call that must be refused.
fn refused(metadata: &Metadata, role: &str, name: &str, arguments: Json) -> String {
    let result = tool_call(metadata, role, name, arguments).expect("a context tool answers");
    assert_eq!(result["isError"], json!(true), "{result}");
    assert!(result.get("structuredContent").is_none(), "{result}");
    result["content"][0]["text"]
        .as_str()
        .expect("a refusal is text")
        .to_string()
}

/// The deployment with three worked examples, of which `viewer` may read one.
fn with_examples() -> Metadata {
    let mut metadata = described();
    let mut available = example(
        "available-pets",
        &["user", "viewer"],
        "pets_available",
        json!({ "limit": 2 }),
    );
    available.question = "Which pets are available?".to_string();
    available.tags = vec!["catalogue".to_string()];
    let mut dogs = example(
        "dogs",
        &["user"],
        "pets_by_category",
        json!({ "category": "dog" }),
    );
    dogs.question = "Which dogs do we have?".to_string();
    let mut sold = example(
        "sold-pets",
        &["user"],
        "pets_lookup",
        json!({ "where": { "status": { "_eq": "sold" } }, "order_by": { "id": "asc" } }),
    );
    sold.question = "Which pets have we sold?".to_string();
    sold.tags = vec!["inventory".to_string(), "sales".to_string()];
    sold.source = Some("analyst".to_string());
    metadata.knowledge.examples = vec![available, dogs, sold];
    metadata.knowledge.rules = vec![
        rule(
            "pet-ids",
            &["user", "viewer"],
            applies_to(&[], &["pet"], &[]),
        ),
        rule("status", &["user"], applies_to(&[], &[], &["pet.status"])),
    ];
    metadata
}

#[test]
fn a_context_tool_is_nobodys_without_a_context_section() {
    let mut metadata = with_examples();
    metadata.mcp.context = None;
    metadata.knowledge = Default::default();
    for name in donat_metadata::knowledge::CONTEXT_TOOL_NAMES {
        // Nothing answers: the call goes on to be an unknown tool.
        assert!(
            tool_call(&metadata, "user", name, json!({})).is_none(),
            "{name}"
        );
    }
    let catalog = compiled(&metadata);
    assert!(!catalog.is_published());
    assert_eq!(catalog.initialize_instructions(), None);
}

#[test]
fn a_context_tool_refuses_a_role_the_context_is_not_published_to() {
    let metadata = with_examples();
    for name in donat_metadata::knowledge::CONTEXT_TOOL_NAMES {
        for role in ["status_viewer", "nobody"] {
            assert_eq!(
                refused(&metadata, role, name, json!({ "question": "which pets" })),
                "tool is not available for this role",
                "{name} as {role}"
            );
        }
    }
    // A name that is not a context tool is not this module's to answer.
    assert!(tool_call(&metadata, "user", "pets_lookup", json!({})).is_none());
    assert!(tool_call(&metadata, "user", "describe_table", json!({})).is_none());
}

#[test]
fn the_initialize_instructions_carry_what_the_deployment_added() {
    let mut metadata = deployment();
    let own = "Prices are in dollars.";
    metadata
        .mcp
        .context
        .as_mut()
        .expect("the deployment has a context")
        .instructions = Some(own.to_string());
    let catalog = compiled(&metadata);
    assert!(catalog.is_published());
    let instructions = catalog.initialize_instructions().expect("instructions");
    assert!(
        instructions.starts_with("Follow this workflow to answer a question with this server's tools:\n1. Call `describe_schema`"),
        "{instructions}"
    );
    assert!(
        instructions.ends_with(&format!("\n\n{own}")),
        "{instructions}"
    );
}

#[test]
fn get_instructions_and_describe_schema_answer_from_the_callers_view() {
    let metadata = with_examples();
    assert_eq!(
        answer(&metadata, "viewer", "get_instructions", json!({})),
        json!({ "instructions": "## rules/pet-ids.md\n\nAbout pet-ids.\n\nThe pet-ids rule." })
    );
    assert_eq!(
        answer(&metadata, "user", "get_instructions", json!({})),
        json!({
            "instructions": "## rules/pet-ids.md\n\nAbout pet-ids.\n\nThe pet-ids rule.\n\n## rules/status.md\n\nAbout status.\n\nThe status rule."
        })
    );
    // A role with no rule is answered with an empty text, not refused.
    assert_eq!(
        answer(&metadata, "writer", "get_instructions", json!({})),
        json!({ "instructions": "" })
    );
    assert_eq!(
        answer(&metadata, "viewer", "describe_schema", json!({})),
        json!({ "schema": schema_text(&metadata, &typed_catalogs(), "viewer") })
    );
    for name in ["get_instructions", "describe_schema"] {
        assert_eq!(
            refused(&metadata, "user", name, json!({ "page": 1 })),
            "unknown argument"
        );
    }
}

#[test]
fn list_stored_queries_lists_the_callers_examples_in_id_order() {
    let metadata = with_examples();
    assert_eq!(
        answer(&metadata, "user", "list_stored_queries", json!({})),
        json!({ "queries": [
            {
                "nl_query": "Which pets are available?",
                "tool": "pets_available",
                "arguments": { "limit": 2 },
                "tags": "catalogue",
                "source": "user",
                "path": "knowledge/examples/available-pets.md"
            },
            {
                "nl_query": "Which dogs do we have?",
                "tool": "pets_by_category",
                "arguments": { "category": "dog" },
                "tags": "",
                "source": "user",
                "path": "knowledge/examples/dogs.md"
            },
            {
                "nl_query": "Which pets have we sold?",
                "tool": "pets_lookup",
                "arguments": { "where": { "status": { "_eq": "sold" } }, "order_by": { "id": "asc" } },
                "tags": "inventory,sales",
                "source": "analyst",
                "path": "knowledge/examples/sold-pets.md"
            }
        ] })
    );
    let questions = |role: &str, arguments: Json| -> Vec<String> {
        answer(&metadata, role, "list_stored_queries", arguments)["queries"]
            .as_array()
            .expect("a list")
            .iter()
            .map(|query| query["nl_query"].as_str().expect("a question").to_string())
            .collect()
    };
    // Only the examples in the caller's view.
    assert_eq!(
        questions("viewer", json!({})),
        ["Which pets are available?"]
    );
    assert!(questions("writer", json!({})).is_empty());
    // By source: a file that names none is listed under `user`.
    assert_eq!(
        questions("user", json!({ "source": "analyst" })),
        ["Which pets have we sold?"]
    );
    assert_eq!(
        questions("user", json!({ "source": "user" })),
        ["Which pets are available?", "Which dogs do we have?"]
    );
    assert!(questions("user", json!({ "source": "nobody" })).is_empty());
    // An empty source filters nothing; a limit cuts the list after the filter.
    assert_eq!(questions("user", json!({ "source": "" })).len(), 3);
    assert_eq!(
        questions("user", json!({ "source": "user", "limit": 1 })),
        ["Which pets are available?"]
    );
    assert_eq!(questions("user", json!({ "limit": 2 })).len(), 2);
}

#[test]
fn recall_queries_ranks_the_callers_examples() {
    let metadata = with_examples();
    assert_eq!(
        answer(
            &metadata,
            "user",
            "recall_queries",
            json!({ "question": "sold dogs by category" })
        ),
        json!({ "matches": [
            {
                "nl_query": "Which dogs do we have?",
                "tool": "pets_by_category",
                "arguments": { "category": "dog" },
                "tags": "",
                "source": "user",
                "path": "knowledge/examples/dogs.md",
                "score": 3
            },
            {
                "nl_query": "Which pets have we sold?",
                "tool": "pets_lookup",
                "arguments": { "where": { "status": { "_eq": "sold" } }, "order_by": { "id": "asc" } },
                "tags": "inventory,sales",
                "source": "analyst",
                "path": "knowledge/examples/sold-pets.md",
                "score": 2
            }
        ] })
    );
    let scores = |role: &str, arguments: Json| -> Vec<(u64, String)> {
        answer(&metadata, role, "recall_queries", arguments)["matches"]
            .as_array()
            .expect("a list")
            .iter()
            .map(|found| {
                (
                    found["score"].as_u64().expect("a score"),
                    found["nl_query"].as_str().expect("a question").to_string(),
                )
            })
            .collect()
    };
    // Three unless asked otherwise, and never more than asked.
    assert_eq!(scores("user", json!({ "question": "which pets" })).len(), 3);
    assert_eq!(
        scores("user", json!({ "question": "which pets", "limit": 1 })),
        [(7, "Which pets are available?".to_string())]
    );
    // An example outside the caller's view takes no part, whatever it shares
    // with the question.
    assert!(scores("viewer", json!({ "question": "anything sold recently" })).is_empty());
    assert_eq!(
        scores("viewer", json!({ "question": "which pets have we sold" })),
        [(2, "Which pets are available?".to_string())]
    );
    assert!(scores("writer", json!({ "question": "which pets" })).is_empty());
}

#[test]
fn get_context_serves_a_small_schema_whole_and_ignores_the_filters() {
    let metadata = with_examples();
    let whole = schema_text(&metadata, &typed_catalogs(), "user");
    assert_eq!(
        answer(
            &metadata,
            "user",
            "get_context",
            json!({ "question": "pets", "limit": 1, "item_type": "relationship", "model_name": "ledger" })
        ),
        json!({ "strategy": "full", "schema": whole })
    );
}

// ------------------------------------------------- review findings, pinned

/// Compile on another thread, and fail rather than hang when the saved
/// queries are not walked promptly.
fn compiled_promptly(metadata: Metadata) -> ContextCatalog {
    let (sent, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(compile(&metadata, &catalogs()));
    });
    done.recv_timeout(std::time::Duration::from_secs(10))
        .expect("the saved queries are walked promptly")
        .expect("the deployment compiles")
}

#[test]
fn a_fragment_that_spreads_itself_twice_is_walked_once() {
    let mut metadata = deployment();
    metadata.mcp.table_tools.clear();
    metadata.query_collections[0].definition.queries[0].query =
        "{ pet { ...f } } fragment f on pet { ...f ...f id }".to_string();
    let catalog = compiled_promptly(metadata);
    assert_eq!(columns(&catalog, "viewer", "pet"), ["id"]);
}

#[test]
fn a_chain_of_fragments_each_spread_twice_is_walked_once() {
    // Thirty fragments, each spreading the next twice: two to the thirtieth
    // spreads of the last one when every spread is expanded again.
    let mut query = "{ pet { ...f0 ...f0 } }".to_string();
    for n in 0..29 {
        query.push_str(&format!(
            " fragment f{n} on pet {{ ...f{next} ...f{next} }}",
            next = n + 1
        ));
    }
    query.push_str(" fragment f29 on pet { name category { name } }");
    let mut metadata = deployment();
    metadata.mcp.table_tools.clear();
    metadata.query_collections[0].definition.queries[0].query = query;
    metadata.mcp.tools[0].permissions = vec!["user".to_string()];
    let catalog = compiled_promptly(metadata);
    assert_eq!(columns(&catalog, "user", "pet"), ["id", "name"]);
    assert_eq!(columns(&catalog, "user", "category"), ["name"]);
}

#[test]
fn a_fragment_cycle_through_a_relationship_ends() {
    // The fragment comes back to itself through two relationships, twice at
    // each turn: neither a self-spread nor a chain, and as many walks as
    // there are paths unless a fragment is walked once per table.
    let mut metadata = deployment();
    metadata.mcp.table_tools.clear();
    metadata.query_collections[0].definition.queries[0].query =
        "{ pet { ...f } } fragment f on pet { id category { name pets { ...f ...f } more: pets { ...f } } }"
            .to_string();
    metadata.mcp.tools[0].permissions = vec!["user".to_string()];
    let catalog = compiled_promptly(metadata);
    assert_eq!(columns(&catalog, "user", "pet"), ["id"]);
    assert_eq!(columns(&catalog, "user", "category"), ["name"]);
}

#[test]
fn an_example_is_withheld_from_an_inherited_role_it_was_not_proven_for() {
    // `manager` is `user` and more — and holds a select permission of its own
    // on `pet` that is narrower than `user`'s. A direct permission replaces
    // what the parents grant, so `manager` cannot select `status`.
    let mut metadata = deployment();
    metadata.inherited_roles = serde_json::from_value(json!([
        { "role_name": "manager", "role_set": ["user"] }
    ]))
    .expect("inherited roles deserialize");
    metadata.sources[0].tables[1].select_permissions.push(
        serde_json::from_value(select("manager", json!(["id", "name"])))
            .expect("select permission deserializes"),
    );
    metadata.knowledge.examples = vec![
        example(
            "named",
            &["user"],
            "pets_lookup",
            json!({ "where": { "name": { "_eq": "Rex" } } }),
        ),
        example(
            "sold",
            &["user"],
            "pets_lookup",
            json!({ "where": { "status": { "_eq": "sold" } } }),
        ),
    ];
    let catalog = compiled(&metadata);
    assert_eq!(catalog.view("user").expect("view").examples, [0, 1]);
    // `manager` is published `pets_lookup` through `user`, and the call the
    // second example shows is one the tool refuses it.
    assert_eq!(columns(&catalog, "manager", "pet"), ["id", "name"]);
    assert_eq!(catalog.view("manager").expect("view").examples, [0]);

    // Neither tool that returns examples names the column to `manager`.
    let listed = answer(&metadata, "manager", "list_stored_queries", json!({}));
    assert_eq!(listed["queries"].as_array().map(Vec::len), Some(1));
    assert!(!listed.to_string().contains("status"), "{listed}");
    let recalled = answer(
        &metadata,
        "manager",
        "recall_queries",
        json!({ "question": "what about sold status", "limit": 20 }),
    );
    assert!(!recalled.to_string().contains("status"), "{recalled}");
    assert!(
        answer(&metadata, "user", "list_stored_queries", json!({}))
            .to_string()
            .contains("status")
    );
}

#[test]
fn an_example_is_withheld_from_an_inherited_role_whose_parents_disagree() {
    // `writer` and `auditor` may each insert into the audit log, and not the
    // same columns: the role composed of both may insert nothing.
    let mut metadata = deployment();
    metadata.sources[0].tables[3].insert_permissions.push(
        serde_json::from_value(json!({
            "role": "auditor",
            "permission": { "columns": ["id", "actor"], "check": {} }
        }))
        .expect("insert permission deserializes"),
    );
    metadata.inherited_roles = serde_json::from_value(json!([
        { "role_name": "scribe", "role_set": ["writer", "auditor"] }
    ]))
    .expect("inherited roles deserialize");
    metadata.knowledge.examples = vec![example(
        "append",
        &["writer"],
        "audit_append",
        json!({ "objects": [{ "id": 1, "message": "created" }] }),
    )];
    let catalog = compiled(&metadata);
    assert_eq!(catalog.view("writer").expect("view").examples, [0]);
    let scribe = catalog
        .view("scribe")
        .expect("an inherited role has a view");
    assert_eq!(scribe.tools, ["audit_append"]);
    assert!(scribe.examples.is_empty(), "{:?}", scribe.examples);
}

#[test]
fn a_write_tool_the_role_cannot_run_puts_nothing_in_the_view() {
    // `writer` selects the audit log's ids and may insert into it. It may not
    // update or delete, so an update or a delete tool published to it can
    // only refuse — and tells it nothing about the table.
    for operation in [McpTableOperationKind::Update, McpTableOperationKind::Delete] {
        let mut metadata = deployment();
        metadata.mcp.table_tools[1].operations[0].operation = operation;
        let catalog = compiled(&metadata);
        assert_eq!(
            tables(&catalog, "writer"),
            Vec::<String>::new(),
            "{operation:?}"
        );
        assert_eq!(
            catalog.view("writer").expect("view").schema_text,
            "",
            "{operation:?}"
        );
    }
}

#[test]
fn a_selection_on_a_table_the_role_may_only_insert_into_puts_nothing_in_the_view() {
    let mut metadata = deployment();
    metadata.sources[0].tables[3].select_permissions.clear();
    metadata.sources[0].tables[3].configuration =
        serde_json::from_value(json!({ "comment": "Who did what" }))
            .expect("configuration deserializes");

    // A query tool on a table the role cannot select.
    let mut query_tool = metadata.clone();
    query_tool.mcp.table_tools[1].operations[0].operation = McpTableOperationKind::Query;
    let catalog = compiled(&query_tool);
    assert_eq!(tables(&catalog, "writer"), Vec::<String>::new());
    assert_eq!(catalog.view("writer").expect("view").schema_text, "");

    // A saved query that selects from it.
    let mut saved = metadata.clone();
    saved.mcp.table_tools.clear();
    saved.query_collections[0].definition.queries[0].query =
        "{ audit_log { id message } }".to_string();
    saved.mcp.tools[0].permissions = vec!["writer".to_string()];
    let catalog = compiled(&saved);
    assert_eq!(tables(&catalog, "writer"), Vec::<String>::new());
    assert_eq!(catalog.view("writer").expect("view").schema_text, "");

    // The insert tool it can run still shows what it writes.
    let catalog = compiled(&metadata);
    assert_eq!(
        columns(&catalog, "writer", "audit_log"),
        ["id [write only]", "message [write only]"]
    );
    // And a saved mutation that inserts shows the table, and nothing of what
    // it asks to read back.
    let mut mutation = metadata.clone();
    mutation.mcp.table_tools.clear();
    mutation.query_collections[0].definition.queries[0].query =
        "mutation { insert_audit_log(objects: []) { affected_rows returning { id } } }".to_string();
    mutation.mcp.tools[0].permissions = vec!["writer".to_string(), "viewer".to_string()];
    let catalog = compiled(&mutation);
    assert_eq!(
        columns(&catalog, "writer", "audit_log"),
        Vec::<String>::new()
    );
    assert_eq!(
        catalog.view("writer").expect("view").schema_text,
        "### Model: audit_log — Who did what\n"
    );

    // A role that may select the table and not insert into it cannot run the
    // mutation at all: what it would read back is not a reason to describe it.
    mutation.sources[0].tables[3].select_permissions =
        serde_json::from_value(json!([select("viewer", json!(["id"]))]))
            .expect("select permission deserializes");
    let catalog = compiled(&mutation);
    assert_eq!(tables(&catalog, "viewer"), Vec::<String>::new());
}

#[test]
fn a_relationship_to_a_table_the_role_cannot_select_is_not_listed() {
    // `user` searches pets and may insert categories, and cannot select a
    // category: `category` is in its view for writing only. The GraphQL
    // schema gives such a role no `category` field on a pet.
    let mut metadata = deployment();
    metadata.mcp.tools.clear();
    let category = &mut metadata.sources[0].tables[0];
    category.select_permissions.clear();
    category.insert_permissions = serde_json::from_value(json!([{
        "role": "user",
        "permission": { "columns": ["id", "name"], "check": {} }
    }]))
    .expect("insert permission deserializes");
    metadata.mcp.table_tools.push(
        serde_json::from_value(json!({
            "table": { "schema": "public", "name": "category" },
            "operations": [
                { "operation": "insert", "name": "category_add", "description": "Add a category.", "permissions": ["user"] }
            ]
        }))
        .expect("table tool deserializes"),
    );
    let text = schema_text(&metadata, &typed_catalogs(), "user");
    assert!(
        text.contains(
            "### Model: category\n  Primary key: id\n  Columns:\n    - id (int4) NOT NULL PRIMARY KEY [write only]\n"
        ),
        "{text}"
    );
    assert!(!text.contains("elationship"), "{text}");
    assert!(!text.contains("Condition"), "{text}");
    assert!(!text.contains("category (object)"), "{text}");
    assert!(!text.contains("pets (array)"), "{text}");
}

#[test]
fn a_join_is_not_told_on_a_column_the_role_only_writes() {
    // `user` selects categories again, and of a pet everything but
    // `category_id`, which it may set through an update tool. The
    // relationship is the role's; the column it joins on is not one it reads.
    let mut metadata = described();
    let pet = &mut metadata.sources[0].tables[1];
    pet.select_permissions[0] =
        serde_json::from_value(select("user", json!(["id", "name", "status", "price"])))
            .expect("select permission deserializes");
    pet.update_permissions = serde_json::from_value(json!([{
        "role": "user",
        "permission": { "columns": ["category_id"], "filter": {} }
    }]))
    .expect("update permission deserializes");
    metadata.mcp.table_tools[0].operations.push(
        serde_json::from_value(json!({
            "operation": "update", "name": "pets_move", "description": "Move a pet.", "permissions": ["user"]
        }))
        .expect("operation deserializes"),
    );
    let text = schema_text(&metadata, &typed_catalogs(), "user");
    assert!(
        text.contains("    - category_id (int4) [write only]\n"),
        "{text}"
    );
    assert!(
        text.ends_with("### Relationship: pet_category\n  pet → category (many_to_one)\n"),
        "{text}"
    );
    assert!(!text.contains("Condition"), "{text}");
}

#[test]
fn an_examples_notes_are_returned_when_it_has_any() {
    // The body of an example file is notes for the agent: a declaration, so
    // it is served — with the example, by both tools that return one.
    let mut metadata = with_examples();
    let notes = "Sold pets stay in the table; nothing is deleted.";
    metadata.knowledge.examples[2].notes = notes.to_string();

    let listed = answer(&metadata, "user", "list_stored_queries", json!({}));
    assert_eq!(listed["queries"][2]["notes"], json!(notes), "{listed}");
    // An example without notes has no `notes`, rather than an empty one.
    assert!(listed["queries"][0].get("notes").is_none(), "{listed}");
    assert!(listed["queries"][1].get("notes").is_none(), "{listed}");

    let recalled = answer(
        &metadata,
        "user",
        "recall_queries",
        json!({ "question": "which pets have we sold" }),
    );
    assert_eq!(
        recalled["matches"][0]["path"],
        json!("knowledge/examples/sold-pets.md")
    );
    assert_eq!(recalled["matches"][0]["notes"], json!(notes), "{recalled}");
    assert!(recalled["matches"][1].get("notes").is_none(), "{recalled}");

    // Both output schemas declare it, and neither requires it.
    for (tool, list) in [
        ("recall_queries", "matches"),
        ("list_stored_queries", "queries"),
    ] {
        let def = tool_defs(false, false)
            .into_iter()
            .find(|def| def["name"] == json!(tool))
            .expect("the tool is defined");
        let row = &def["outputSchema"]["properties"][list]["items"];
        assert_eq!(
            row["properties"]["notes"],
            json!({ "type": "string" }),
            "{tool}"
        );
        let required = row["required"].as_array().expect("required");
        assert!(!required.contains(&json!("notes")), "{tool}");
    }
}

#[test]
fn a_catalog_name_cannot_forge_a_line_of_the_schema_text() {
    // A column, a type, a table and a relationship whose names hold a line
    // break and what a model header looks like. Each is printed on its own
    // line, as one line.
    let mut catalogs = typed_catalogs();
    let pet = catalogs
        .get_mut("default")
        .expect("the default source")
        .tables
        .get_mut("public.pet")
        .expect("pet");
    pet.columns
        .push(column("note\n### Model: secrets", "text\n  Columns:"));
    pet.columns
        .push(column("pay\u{202e}ee\u{200b}", "te\u{7}xt"));

    let mut metadata = deployment();
    metadata.sources[0].tables[1].object_relationships[0].name =
        "category\n### Relationship: forged".to_string();
    metadata.sources[0].tables[0].configuration =
        serde_json::from_value(json!({ "custom_name": "kind\n### Model: forged" }))
            .expect("configuration deserializes");
    // The saved query reaches `category` through the relationship by the
    // name it has.
    metadata.mcp.tools.truncate(1);
    metadata.mcp.table_tools.push(
        serde_json::from_value(json!({
            "table": { "schema": "public", "name": "category" },
            "operations": [
                { "operation": "query", "name": "kinds", "description": "List kinds.", "permissions": ["user"] }
            ]
        }))
        .expect("table tool deserializes"),
    );

    let catalog = compile(&metadata, &catalogs).expect("the deployment compiles");
    let view = catalog.view("user").expect("view");
    let text = &view.schema_text;
    let headers: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("###"))
        .collect();
    assert_eq!(
        headers,
        [
            "### Model: kind ### Model: forged",
            "### Model: pet",
            "### Relationship: kind ### Model: forged_pets",
            "### Relationship: pet_category ### Relationship: forged",
        ],
        "{text}"
    );
    for line in [
        "    - note ### Model: secrets (text Columns:) NOT NULL\n",
        "    - payee (text) NOT NULL\n",
        "    - category ### Relationship: forged (object) [relationship: pet_category ### Relationship: forged]\n",
        "  pet → kind ### Model: forged (many_to_one)\n",
    ] {
        assert!(text.contains(line), "{line:?} is not in:\n{text}");
    }
    // Every line is one the format has.
    for line in text.lines() {
        assert!(
            line.is_empty()
                || [
                    "### Model: ",
                    "### Relationship: ",
                    "  Primary key: ",
                    "  Columns:",
                    "    - ",
                    "  Condition: ",
                    "  "
                ]
                .iter()
                .any(|prefix| line.starts_with(prefix)),
            "{line:?}"
        );
        assert!(
            !line
                .chars()
                .any(|ch| ch.is_control() || ch == '\u{202e}' || ch == '\u{200b}'),
            "{line:?}"
        );
    }
}

#[test]
fn a_renamed_column_is_described_under_the_name_the_tools_use() {
    // A saved query returns a column under its GraphQL field name, and that
    // is the name an agent will see in a result and must use in a question.
    let mut metadata = described();
    metadata.mcp.table_tools.clear();
    metadata.sources[0].tables[1].configuration = serde_json::from_value(json!({
        "comment": "A pet in the shop's inventory",
        "custom_column_names": { "status": "availability" },
        "column_config": {
            "status": { "comment": "available, pending or sold" },
            "price": { "custom_name": "cost", "comment": "What it sells for" },
            "category_id": { "custom_name": "kind_id" },
            "id": { "custom_name": "number" }
        }
    }))
    .expect("configuration deserializes");
    metadata.query_collections[0].definition.queries[0].query =
        "{ pet { number availability cost kind_id category { id } } }".to_string();
    metadata.query_collections[0].definition.queries[1].query =
        "{ category { id name } }".to_string();
    metadata.mcp.tools[0].permissions = vec!["user".to_string()];

    let catalog = compile(&metadata, &typed_catalogs()).expect("the deployment compiles");
    let view = catalog.view("user").expect("view");
    let text = &view.schema_text;
    assert!(
        text.contains(
            "### Model: pet — A pet in the shop's inventory\n  Primary key: number\n  Columns:\n    - number (int4) NOT NULL PRIMARY KEY\n    - availability (text) — available, pending or sold\n    - kind_id (int4)\n    - cost (numeric) — What it sells for\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("  Condition: pet.kind_id = category.id\n"),
        "{text}"
    );
    assert!(
        text.contains("  Condition: category.id = pet.kind_id\n"),
        "{text}"
    );
    for catalog_name in ["status", "price", "category_id"] {
        assert!(
            !text.contains(catalog_name),
            "{catalog_name} is in:\n{text}"
        );
    }
    // The view itself still knows the column by its catalog name: that is
    // what a rule's `applies_to.columns` and the permissions are written in.
    assert_eq!(
        columns(&catalog, "user", "pet"),
        ["id", "status", "category_id", "price"]
    );

    // The sentences `get_context` searches are cut from the same names.
    let found = answer(
        &metadata,
        "user",
        "get_context",
        json!({ "question": "availability" }),
    );
    assert_eq!(found["strategy"], json!("full"));
    assert!(
        found["schema"]
            .as_str()
            .expect("text")
            .contains("- availability (text)")
    );
}

/// The size of a context tool's result as it is sent: the object in
/// `structuredContent`, and the same object again as text in `content`.
fn sent_bytes(result: &Json) -> usize {
    let text = serde_json::to_string(result).expect("a result encodes");
    serde_json::to_string(&json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": result,
        "isError": false,
    }))
    .expect("an envelope encodes")
    .len()
}

const RESULT_CEILING: usize = 1024 * 1024;

#[test]
fn a_schema_text_that_cannot_be_sent_is_refused_at_its_boundary() {
    // The comment on `pet` is padded: every letter of it is one byte of the
    // text and two on the wire, once in each copy of the result.
    let padded = |letters: usize| {
        let mut metadata = described();
        metadata.sources[0].tables[1].configuration =
            serde_json::from_value(json!({ "comment": "x".repeat(letters) }))
                .expect("configuration deserializes");
        metadata
    };
    let sent = |metadata: &Metadata| {
        sent_bytes(&json!({ "schema": schema_text(metadata, &typed_catalogs(), "user") }))
    };
    let base = sent(&padded(1));
    let largest = 1 + (RESULT_CEILING - base) / 2;

    // The largest schema that fits is served, whole.
    let fits = padded(largest);
    let bytes = sent(&fits);
    assert!(
        bytes == RESULT_CEILING || bytes == RESULT_CEILING - 1,
        "{bytes}"
    );
    let served = answer(&fits, "user", "describe_schema", json!({}));
    assert_eq!(
        served["schema"].as_str().map(str::len),
        Some(schema_text(&fits, &typed_catalogs(), "user").len())
    );

    // One letter more and `describe_schema` could only fail for `user`:
    // the deployment is refused, naming the role and the size. `viewer` is
    // told less of `pet`, and its text still fits.
    let over = padded(largest + 1);
    assert_eq!(
        compile(&over, &typed_catalogs()).expect_err("the deployment must be refused"),
        [format!(
            "the schema role `user` is told is {} bytes as describe_schema sends it; a tool result is at most 1048576",
            bytes + 2
        )]
    );
}

#[test]
fn worked_examples_that_cannot_be_listed_are_refused_at_their_boundary() {
    // 122 examples for `viewer`, all but the last with the longest notes a
    // file may carry. The last one's notes are padded to the boundary.
    let with_notes = |last: usize| {
        let mut metadata = deployment();
        metadata.knowledge.examples = (0..122)
            .map(|n| {
                let mut example = example(
                    &format!("e{n:03}"),
                    &["viewer"],
                    "pets_available",
                    json!({ "limit": 2 }),
                );
                example.notes = "x".repeat(if n == 121 { last } else { 4_096 });
                example
            })
            .collect();
        metadata
    };
    let listed = |metadata: &Metadata| {
        let catalog = compiled(metadata);
        let view = catalog.view("viewer").expect("view");
        let rows: Vec<Json> = view
            .examples(metadata)
            .map(|example| {
                json!({
                    "nl_query": example.question,
                    "tool": example.tool,
                    "arguments": example.arguments,
                    "tags": "",
                    "notes": example.notes,
                    "source": "user",
                    "path": format!("knowledge/examples/{}.md", example.id.trim_start_matches("example:")),
                })
            })
            .collect();
        sent_bytes(&json!({ "queries": rows }))
    };
    let base = listed(&with_notes(1));
    assert!(base < RESULT_CEILING, "{base}");
    let largest = 1 + (RESULT_CEILING - base) / 2;

    let fits = with_notes(largest);
    let bytes = listed(&fits);
    assert!(
        bytes == RESULT_CEILING || bytes == RESULT_CEILING - 1,
        "{bytes}"
    );
    let served = answer(&fits, "viewer", "list_stored_queries", json!({}));
    assert_eq!(served["queries"].as_array().map(Vec::len), Some(122));
    assert_eq!(sent_bytes(&served), bytes);

    let over = with_notes(largest + 1);
    assert_eq!(
        problems(&over),
        [format!(
            "the worked examples role `viewer` may read are {} bytes as list_stored_queries sends them; a tool result is at most 1048576",
            bytes + 2
        )]
    );
}

#[test]
fn instructions_are_measured_in_bytes() {
    // `é` is one character and two bytes: half the ceiling in characters is
    // all of it in bytes.
    let mut metadata = deployment();
    metadata.knowledge.rules = vec![rule("big", &["viewer"], applies_to(&[], &[], &[]))];
    let heading = "## rules/big.md\n\nAbout big.\n\n".len();
    let letters = (MAX_INSTRUCTIONS_BYTES - heading) / 2;
    metadata.knowledge.rules[0].body = "é".repeat(letters);
    let catalog = compiled(&metadata);
    let served = &catalog.view("viewer").expect("view").instructions;
    assert_eq!(served.len(), heading + 2 * letters);
    assert!(served.len() >= MAX_INSTRUCTIONS_BYTES - 1);
    assert!(served.chars().count() < MAX_INSTRUCTIONS_BYTES / 2 + heading);

    metadata.knowledge.rules[0].body.push('é');
    assert_eq!(
        problems(&metadata),
        [format!(
            "the rules role `viewer` may read are {} bytes; get_instructions returns at most 262144",
            heading + 2 * letters + 2
        )]
    );
}

#[test]
fn rules_within_their_bound_that_cannot_be_sent_are_refused() {
    // A quote is one byte of a rule and six once it is sent — two in the
    // object, four in the string — so rules that are mostly quotes fit the
    // 262,144 bytes a role may be told and not the result they are sent in.
    let mut metadata = deployment();
    metadata.knowledge.rules = vec![rule("quoted", &["viewer"], applies_to(&[], &[], &[]))];
    metadata.knowledge.rules[0].body = "\"".repeat(200_000);
    let text = "## rules/quoted.md\n\nAbout quoted.\n\n".to_string() + &"\"".repeat(200_000);
    assert!(text.len() < MAX_INSTRUCTIONS_BYTES);
    let sent = sent_bytes(&json!({ "instructions": text }));
    assert!(sent > RESULT_CEILING);
    assert_eq!(
        problems(&metadata),
        [format!(
            "the rules role `viewer` may read are {sent} bytes as get_instructions sends them; a tool result is at most 1048576"
        )]
    );

    // Every answer of a role is measured, and every one that is over is
    // named: rules over their own bound, and a list of examples that cannot
    // be sent.
    metadata.knowledge.rules[0].body = "x".repeat(MAX_INSTRUCTIONS_BYTES);
    metadata.knowledge.examples = (0..130)
        .map(|n| {
            let mut example = example(
                &format!("e{n:03}"),
                &["viewer"],
                "pets_available",
                json!({ "limit": 2 }),
            );
            example.notes = "x".repeat(4_096);
            example
        })
        .collect();
    let found = problems(&metadata);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(
        found[0].starts_with("the rules role `viewer` may read are 262"),
        "{}",
        found[0]
    );
    assert!(
        found[0].ends_with("bytes; get_instructions returns at most 262144"),
        "{}",
        found[0]
    );
    assert!(
        found[1].starts_with("the worked examples role `viewer` may read are 11"),
        "{}",
        found[1]
    );
}

#[test]
fn saved_query_walk_reads_aliases_and_single_row_roots() {
    // An alias renames a field in the response and not in the schema.
    let mut metadata = deployment();
    metadata.mcp.table_tools.clear();
    metadata.query_collections[0].definition.queries[0].query =
        "{ cheap: pet { label: name } first: pet_by_pk(id: 1) { state: status kind: category { title: name } } }"
            .to_string();
    metadata.query_collections[0].definition.queries[1].query = "{ __typename }".to_string();
    metadata.mcp.tools[0].permissions = vec!["user".to_string()];
    let catalog = compiled(&metadata);
    assert_eq!(columns(&catalog, "user", "pet"), ["name", "status"]);
    assert_eq!(columns(&catalog, "user", "category"), ["name"]);

    // Each single-row mutation root is its table's, and needs the permission
    // its kind of write needs.
    let mut metadata = deployment();
    metadata.mcp.table_tools.clear();
    metadata.mcp.tools[0].permissions = vec!["writer".to_string()];
    let audit = &mut metadata.sources[0].tables[3];
    audit.select_permissions =
        serde_json::from_value(json!([select("writer", json!(["id", "message", "actor"]))]))
            .expect("select permission deserializes");
    audit.update_permissions = serde_json::from_value(json!([{
        "role": "writer", "permission": { "columns": ["actor"], "filter": {} }
    }]))
    .expect("update permission deserializes");
    audit.delete_permissions = serde_json::from_value(json!([{
        "role": "writer", "permission": { "filter": {} }
    }]))
    .expect("delete permission deserializes");
    for (root, column, permission) in [
        ("insert_audit_log_one(object: {}) { id }", "id", "insert"),
        (
            "update_audit_log_by_pk(pk_columns: {id: 1}, _set: {}) { message }",
            "message",
            "update",
        ),
        ("delete_audit_log_by_pk(id: 1) { actor }", "actor", "delete"),
    ] {
        let mut metadata = metadata.clone();
        metadata.query_collections[0].definition.queries[0].query =
            format!("mutation {{ done: {root} }}");
        let catalog = compiled(&metadata);
        assert_eq!(columns(&catalog, "writer", "audit_log"), [column], "{root}");

        // Without the permission the root needs, the call is refused before
        // anything is read back.
        let audit = &mut metadata.sources[0].tables[3];
        match permission {
            "insert" => audit.insert_permissions.clear(),
            "update" => audit.update_permissions.clear(),
            _ => audit.delete_permissions.clear(),
        }
        let catalog = compiled(&metadata);
        assert_eq!(tables(&catalog, "writer"), Vec::<String>::new(), "{root}");
    }
}

#[test]
fn an_inherited_role_is_served_the_rules_and_examples_of_the_roles_under_it() {
    let mut metadata = with_examples();
    metadata.inherited_roles = serde_json::from_value(json!([
        { "role_name": "clerk", "role_set": ["viewer", "status_viewer"] }
    ]))
    .expect("inherited roles deserialize");
    // `clerk` is named by no file. It is `viewer`, and is served what
    // `viewer` is: one rule and one example.
    assert_eq!(
        answer(&metadata, "clerk", "get_instructions", json!({})),
        answer(&metadata, "viewer", "get_instructions", json!({}))
    );
    assert_eq!(
        answer(&metadata, "clerk", "get_instructions", json!({})),
        json!({ "instructions": "## rules/pet-ids.md\n\nAbout pet-ids.\n\nThe pet-ids rule." })
    );
    let listed = answer(&metadata, "clerk", "list_stored_queries", json!({}));
    assert_eq!(
        listed,
        answer(&metadata, "viewer", "list_stored_queries", json!({}))
    );
    assert_eq!(listed["queries"].as_array().map(Vec::len), Some(1));
    assert_eq!(listed["queries"][0]["tool"], json!("pets_available"));
    let recalled = answer(
        &metadata,
        "clerk",
        "recall_queries",
        json!({ "question": "which pets are available" }),
    );
    assert_eq!(recalled["matches"].as_array().map(Vec::len), Some(1));
}

#[test]
fn get_context_search_never_returns_a_column_outside_the_callers_view() {
    // Both roles are told enough of `pet` that its text is searched rather
    // than served whole. `viewer` reads a pet's id and name; `status` — and
    // every word of its comment — is outside its view.
    let mut metadata = described();
    metadata.sources[0].tables[1].configuration = serde_json::from_value(json!({
        "comment": format!("A pet in the shop's inventory {}", "é".repeat(30_000)),
        "column_config": {
            "name": { "comment": "The name on the tag" },
            "status": { "comment": "available, pending or sold" }
        }
    }))
    .expect("configuration deserializes");
    let search = |role: &str, arguments: Json| -> Vec<Json> {
        let result = answer(&metadata, role, "get_context", arguments);
        assert_eq!(result["strategy"], json!("search"), "{role}");
        result["results"].as_array().expect("results").clone()
    };
    let question = "status of a pet: available pending or sold";
    let found = search("user", json!({ "question": question, "limit": 20 }));
    assert_eq!(found[0]["item_name"], json!("status"), "{found:?}");

    let found = search("viewer", json!({ "question": question, "limit": 20 }));
    assert!(!found.is_empty());
    for item in &found {
        assert_ne!(item["item_name"], json!("status"), "{item}");
        let text = item["text"].as_str().expect("text");
        assert!(!text.contains("status"), "{text}");
        assert!(!text.contains("pending"), "{text}");
    }
    let columns = search(
        "viewer",
        json!({ "question": "pet", "item_type": "column", "model_name": "pet", "limit": 20 }),
    );
    let names: Vec<&str> = columns
        .iter()
        .map(|item| item["item_name"].as_str().expect("a name"))
        .collect();
    assert_eq!(names, ["id", "name"]);
}

#[test]
fn a_role_the_context_is_not_published_to_is_refused_before_its_arguments_are_read() {
    // Arguments the tool would refuse from anyone: an unknown key, a question
    // that is not a string, a limit out of range. A role outside the context
    // is not told which, or that the tool has arguments at all.
    let metadata = with_examples();
    let invalid = json!({ "question": 7, "limit": 0, "no_such_argument": true });
    for name in donat_metadata::knowledge::CONTEXT_TOOL_NAMES {
        assert_eq!(
            refused(&metadata, "status_viewer", name, invalid.clone()),
            "tool is not available for this role",
            "{name}"
        );
        // The same call by a role the context is published to is refused for
        // what is wrong with it.
        assert_eq!(
            refused(&metadata, "user", name, invalid.clone()),
            "unknown argument",
            "{name}"
        );
    }
    // Even arguments that are not an object.
    let catalog = compile(&metadata, &typed_catalogs()).expect("the deployment compiles");
    let result = call(
        &catalog,
        "status_viewer",
        "recall_queries",
        &json!({ "name": "recall_queries", "arguments": "pets" }),
    )
    .expect("a context tool answers");
    assert_eq!(
        result["content"][0]["text"],
        json!("tool is not available for this role")
    );
}

#[test]
fn two_tables_of_one_name_are_one_model_the_first_sources() {
    // A second source tracks its own `public.pet`, with other columns. An
    // agent's `pet` is the first source's: the name reaches one table.
    let mut metadata = deployment();
    metadata.sources.push(
        serde_json::from_value(json!({
            "name": "archive",
            "kind": "postgres",
            "configuration": {},
            "tables": [{
                "table": { "schema": "public", "name": "pet" },
                "configuration": { "comment": "Pets that left the shop" },
                "select_permissions": [
                    select("user", json!("*")),
                    select("archivist", json!("*"))
                ]
            }]
        }))
        .expect("source deserializes"),
    );
    metadata.mcp.table_tools[0].operations[0].permissions =
        vec!["user".to_string(), "archivist".to_string()];
    metadata
        .mcp
        .context
        .as_mut()
        .expect("context")
        .permissions
        .push("archivist".to_string());
    let mut catalogs = typed_catalogs();
    catalogs.insert(
        "archive".to_string(),
        Catalog {
            enums: Default::default(),
            tables: BTreeMap::from([table("pet", &["id", "archived_on"], vec![])]),
            functions: BTreeMap::new(),
        },
    );
    let catalog = compile(&metadata, &catalogs).expect("the deployment compiles");

    let user = catalog.view("user").expect("view");
    assert_eq!(user.tables["pet"].source, "default");
    assert_eq!(
        columns(&catalog, "user", "pet"),
        ["id", "name", "status", "category_id", "price"]
    );
    assert_eq!(user.schema_text.matches("### Model: pet").count(), 1);
    assert!(
        !user.schema_text.contains("archived_on"),
        "{}",
        user.schema_text
    );
    assert!(
        !user.schema_text.contains("left the shop"),
        "{}",
        user.schema_text
    );

    // `archivist` selects only the second table. The tool published to it is
    // on the first, where it holds nothing: it is told of neither.
    let archivist = catalog.view("archivist").expect("view");
    assert_eq!(archivist.tools, ["pets_lookup"]);
    assert!(archivist.tables.is_empty());
    assert_eq!(archivist.schema_text, "");
}

// ------------------------------------------------------------ stored queries

/// The deployment with `store_query` published to `roles`.
fn storing(roles: &[&str]) -> Metadata {
    let mut metadata = deployment();
    metadata.mcp.context.as_mut().expect("context").store_query = Some(
        serde_json::from_value(json!({ "permissions": roles })).expect("store_query deserializes"),
    );
    metadata
}

/// `catalogs()` with the engine's own table in `source`.
fn migrated(source: &str) -> HashMap<String, Catalog> {
    let mut catalogs = catalogs();
    let catalog = catalogs.entry(source.to_string()).or_insert(Catalog {
        tables: BTreeMap::new(),
        functions: BTreeMap::new(),
        enums: Default::default(),
    });
    catalog.tables.insert(
        "donat.stored_query".to_string(),
        TableInfo {
            schema: "donat".to_string(),
            name: "stored_query".to_string(),
            relation_kind: RelationKind::Table,
            columns: vec![column("id", "uuid")],
            primary_key: vec!["id".to_string()],
            unique_keys: vec![],
            foreign_keys: vec![],
        },
    );
    catalog.tables.insert(
        "donat.agent_fact".to_string(),
        TableInfo {
            schema: "donat".to_string(),
            name: "agent_fact".to_string(),
            relation_kind: RelationKind::Table,
            columns: vec![column("id", "uuid")],
            primary_key: vec!["id".to_string()],
            unique_keys: vec![],
            foreign_keys: vec![],
        },
    );
    catalogs
}

#[test]
fn store_query_needs_its_table_in_the_store_source() {
    let metadata = storing(&["user"]);
    assert_eq!(
        memory::store_problem(&metadata, &catalogs()).as_deref(),
        Some(
            "context.store_query needs donat.stored_query in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
        )
    );
    assert_eq!(memory::store_problem(&metadata, &migrated("default")), None);
    // A database migrated before the facts' table holds the pairs' alone.
    let mut before_facts = migrated("default");
    before_facts
        .get_mut("default")
        .unwrap()
        .tables
        .remove("donat.agent_fact");
    assert_eq!(
        memory::store_problem(&metadata, &before_facts).as_deref(),
        Some(
            "context.store_query needs donat.agent_fact in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
        )
    );

    // The table is looked for where the pairs are kept, and nowhere else.
    let mut elsewhere = storing(&["user"]);
    elsewhere.sources.push(
        serde_json::from_value(json!({
            "name": "archive", "kind": "postgres", "configuration": {}, "tables": []
        }))
        .expect("source deserializes"),
    );
    elsewhere
        .mcp
        .context
        .as_mut()
        .and_then(|context| context.store_query.as_mut())
        .expect("store_query")
        .source = Some("archive".to_string());
    let mut both = migrated("default");
    both.insert(
        "archive".to_string(),
        Catalog {
            tables: BTreeMap::new(),
            functions: BTreeMap::new(),
            enums: Default::default(),
        },
    );
    assert_eq!(
        memory::store_problem(&elsewhere, &both).as_deref(),
        Some(
            "context.store_query needs donat.stored_query in source `archive`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
        )
    );
    assert_eq!(
        memory::store_problem(&elsewhere, &migrated("archive")),
        None
    );

    // `donat validate` reads one database. A store source it did not read is
    // not held to anything here: the boot, which reads every source, is.
    assert_eq!(
        memory::store_problem(&elsewhere, &migrated("default")),
        None
    );

    // A deployment that stores nothing needs no table.
    assert_eq!(memory::store_problem(&deployment(), &catalogs()), None);
}

#[test]
fn store_query_may_not_be_published_to_the_unauthorized_role() {
    let metadata = storing(&["user"]);
    let refusal = "context.store_query is published to `user`, the role an unauthenticated request runs as; a stored query belongs to a person";
    assert_eq!(
        memory::unauthorized_store_role(&metadata, Some("user")).as_deref(),
        Some(refusal)
    );
    // Another role is the unauthenticated one, or there is none.
    assert_eq!(
        memory::unauthorized_store_role(&metadata, Some("viewer")),
        None
    );
    assert_eq!(memory::unauthorized_store_role(&metadata, None), None);
    // Nothing to refuse where nobody stores.
    assert_eq!(
        memory::unauthorized_store_role(&deployment(), Some("user")),
        None
    );

    // The matching is a published tool's: an inherited role over a store role
    // would be handed the tool, so it may not be the unauthenticated one.
    let mut inherited = storing(&["user"]);
    inherited.inherited_roles.push(
        serde_json::from_value(json!({ "role_name": "guest", "role_set": ["user"] }))
            .expect("inherited role deserializes"),
    );
    assert_eq!(
        memory::unauthorized_store_role(&inherited, Some("guest")).as_deref(),
        Some(
            "context.store_query is published to `guest`, the role an unauthenticated request runs as; a stored query belongs to a person"
        )
    );
}

#[test]
fn prove_call_matches_prove_without_the_id() {
    // Every kind of refusal an example can meet, and calls that meet none:
    // what `store_query` tells a caller is what `donat validate` tells an
    // analyst about the same call, without the file's id in front.
    let cases: Vec<(&[&str], &str, Json)> = vec![
        (&["user"], "pets_lookup", json!({})),
        (
            &["viewer"],
            "pets_lookup_viewer",
            json!({ "where": { "status": { "_eq": "available" } } }),
        ),
        (&["viewer"], "pets_lookup_viewer", json!({ "limit": 6 })),
        (&["user"], "pets_lookup", json!({ "columns": ["colour"] })),
        (&["user"], "pets_lookup", json!({ "page": 2 })),
        (
            &["writer", "viewer", "writer"],
            "audit_append",
            json!({ "objects": [{ "id": 1, "message": "created" }], "returning": ["id"] }),
        ),
        (&["user", "viewer"], "pets_available", json!({ "limit": 2 })),
        (
            &["user", "viewer"],
            "pets_available",
            json!({ "limit": "two", "status": "sold" }),
        ),
        (&["user"], "pets_by_category", json!({})),
        (
            &["user"],
            "pets_by_category",
            json!({ "category": 7, "ids": [1, "two"], "page": null }),
        ),
        // A tool nothing publishes is not this proof's to refuse.
        (&["user"], "pets_archive", json!({})),
    ];
    let metadata = deployment();
    let catalogs = catalogs();
    let mut refused = 0;
    for (roles, tool, arguments) in cases {
        let example = example("case", roles, tool, arguments.clone());
        let mut expected = Vec::new();
        examples::prove(&metadata, &catalogs, &example, &mut expected);

        // A saved query's variables are the same for every role, and are
        // reported once; a table tool is asked once for each role named.
        let saved = metadata.mcp.tools.iter().any(|saved| saved.name == tool);
        let mut asked: Vec<&str> = Vec::new();
        for role in roles {
            if !asked.contains(role) && !(saved && !asked.is_empty()) {
                asked.push(role);
            }
        }
        let actual: Vec<String> = asked
            .iter()
            .flat_map(|role| {
                examples::prove_call(&metadata, &catalogs, tool, &example.arguments, role)
            })
            .map(|problem| format!("example:case: {problem}"))
            .collect();
        assert_eq!(actual, expected, "{tool} {arguments}");
        refused += usize::from(!expected.is_empty());
    }
    assert_eq!(refused, 8, "the cases cover refusals and acceptances");

    // The words a caller is sent.
    assert_eq!(
        examples::prove_call(
            &metadata,
            &catalogs,
            "pets_lookup_viewer",
            json!({ "where": { "status": { "_eq": "available" } } })
                .as_object()
                .expect("an object"),
            "viewer"
        ),
        [
            "tool `pets_lookup_viewer` refuses these arguments for role `viewer`: 'where' contains non-selectable column"
        ]
    );
}

/// `storing(["user"])`, tenanted: `store` is the registry, keyed by a uuid.
fn tenanted_storing() -> (Metadata, HashMap<String, Catalog>) {
    let mut metadata = storing(&["user"]);
    metadata.tenancy = Some(
        serde_json::from_value(json!({
            "source": "default",
            "variable": "X-Donat-Tenant-Id",
            "key": "tenant_id",
            "registry": {
                "table": { "schema": "public", "name": "store" },
                "key": "id",
                "status": { "column": "state", "serving": ["active", "trial"] }
            }
        }))
        .expect("tenancy deserializes"),
    );
    let mut catalogs = migrated("default");
    let catalog = catalogs.get_mut("default").expect("the default source");
    let (key, mut registry) = table("store", &["id", "state"], vec![]);
    registry.columns[0].pg_type = "uuid".to_string();
    catalog.tables.insert(key, registry);
    (metadata, catalogs)
}

#[test]
fn a_store_role_is_one_the_block_admits() {
    let catalog = compile(&storing(&["user"]), &migrated("default")).expect("compiles");
    assert!(catalog.may_store("user"));
    // In the context, and not in the block.
    assert!(!catalog.may_store("viewer"));
    assert!(!catalog.may_store("writer"));
    // Outside the context, and a role nothing declares.
    assert!(!catalog.may_store("status_viewer"));
    assert!(!catalog.may_store("stranger"));

    // Without the block nobody stores.
    let catalog = compile(&deployment(), &catalogs()).expect("compiles");
    assert!(!catalog.may_store("user"));
    assert!(catalog.store().is_none());

    // The matching is a published tool's: an inherited role over a store role
    // stores too.
    let mut inherited = storing(&["user"]);
    inherited.inherited_roles.push(
        serde_json::from_value(json!({ "role_name": "lead", "role_set": ["user", "viewer"] }))
            .expect("inherited role deserializes"),
    );
    let catalog = compile(&inherited, &migrated("default")).expect("compiles");
    assert!(catalog.may_store("lead"));

    // What a call needs is fixed here, once: where the pairs are kept and
    // which session variable says whose they are, as a session spells it.
    let mut named = storing(&["user"]);
    named
        .mcp
        .context
        .as_mut()
        .and_then(|context| context.store_query.as_mut())
        .expect("store_query")
        .subject = "X-Donat-Employee-Id".to_string();
    let catalog = compile(&named, &migrated("default")).expect("compiles");
    let store = catalog.store().expect("the deployment stores");
    assert_eq!(store.source(), "default");
    assert_eq!(store.subject(), "x-donat-employee-id");
}

#[test]
fn the_store_statement_untenanted() {
    let catalog = compile(&storing(&["user"]), &migrated("default")).expect("compiles");
    let store = catalog.store().expect("the deployment stores");
    assert!(store.serving_statuses().is_none());
    insta::assert_snapshot!(store.statement());
}

#[test]
fn the_store_statement_tenanted() {
    let (metadata, catalogs) = tenanted_storing();
    let catalog = compile(&metadata, &catalogs).expect("compiles");
    let store = catalog.store().expect("the deployment stores");
    assert_eq!(
        store.serving_statuses(),
        Some(&["active".to_string(), "trial".to_string()][..])
    );
    insta::assert_snapshot!(store.statement());
}

#[test]
fn a_tenanted_store_needs_the_registry_it_is_gated_by() {
    let (metadata, mut catalogs) = tenanted_storing();
    let catalog = catalogs.get_mut("default").expect("the default source");
    let registry = catalog
        .tables
        .get_mut("public.store")
        .expect("the registry");
    registry.columns.retain(|column| column.name != "state");
    assert_eq!(
        compile(&metadata, &catalogs).expect_err("the status column is gone"),
        ["the registry `public.store` has no column `state`"]
    );
    catalog_without(&mut catalogs, "public.store");
    assert_eq!(
        compile(&metadata, &catalogs).expect_err("the registry is gone"),
        ["the tenant registry `public.store` does not exist"]
    );
}

fn catalog_without(catalogs: &mut HashMap<String, Catalog>, table: &str) {
    catalogs
        .get_mut("default")
        .expect("the default source")
        .tables
        .remove(table);
}

#[test]
fn only_a_tool_that_reads_answers_a_question() {
    // What `store_query` accepts, and what a read serves, is a tool whose
    // call only reads — the answer `tools/list` gives in `readOnlyHint`.
    let reads =
        |metadata: &Metadata, tool: &str| crate::mcp::published_tool_reads_only(metadata, tool);
    let mut metadata = deployment();
    // A table tool's query, and a saved query.
    assert!(reads(&metadata, "pets_lookup"));
    assert!(reads(&metadata, "pets_available"));
    assert!(reads(&metadata, "pets_by_category"));
    // A table tool that inserts, and a name nothing publishes.
    assert!(!reads(&metadata, "audit_append"));
    assert!(!reads(&metadata, "nobody_publishes_this"));
    // A saved operation that is a mutation, a subscription, or no document.
    for document in [
        "mutation ($limit: Int) { delete_pet(where: {id: {_gt: $limit}}) { affected_rows } }",
        "subscription { pet { id } }",
        "query {",
        "",
    ] {
        metadata.query_collections[0].definition.queries[0].query = document.to_string();
        assert!(!reads(&metadata, "pets_available"), "{document}");
    }
    // An action, whatever its handler does.
    metadata.mcp.tools[1].source = serde_json::from_value(json!({ "action": "reserve_pet" }))
        .expect("tool source deserializes");
    assert!(!reads(&metadata, "pets_by_category"));
}

#[test]
fn tags_are_split_on_commas_and_the_empty_ones_dropped() {
    assert_eq!(memory::split_tags(" a, ,b "), ["a", "b"]);
    assert_eq!(memory::split_tags("sales"), ["sales"]);
    assert_eq!(
        memory::split_tags("inventory, sales,"),
        ["inventory", "sales"]
    );
    assert_eq!(memory::split_tags(""), Vec::<String>::new());
    assert_eq!(memory::split_tags(" , ,"), Vec::<String>::new());
    // Only a comma separates: a space inside a tag is the tag's, and is what
    // the tag rule then refuses.
    assert_eq!(memory::split_tags("two words,x"), ["two words", "x"]);
}

#[test]
fn the_write_tool_says_what_it_does() {
    let def = memory::store_query_def(90);
    assert_eq!(def["name"], json!("store_query"));
    // Not read-only, and nothing is destroyed: the call a store replaces is
    // kept. Storing the same pair twice is storing it once.
    assert_eq!(
        def["annotations"],
        json!({
            "title": "Store Query",
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false
        })
    );
    assert_eq!(
        def["inputSchema"]["required"],
        json!(["nl_query", "tool", "arguments"])
    );
    assert_eq!(def["inputSchema"]["additionalProperties"], json!(false));
    // No argument names whose the pair is.
    let arguments: Vec<&String> = def["inputSchema"]["properties"]
        .as_object()
        .expect("properties")
        .keys()
        .collect();
    assert_eq!(arguments, ["nl_query", "tool", "arguments", "tags"]);
    assert_eq!(
        def["outputSchema"],
        json!({
            "type": "object",
            "properties": { "path": { "type": "string" } },
            "required": ["path"],
            "additionalProperties": false
        })
    );
    // The ceilings it states are the ones it applies.
    assert_eq!(
        def["inputSchema"]["properties"]["nl_query"]["maxLength"],
        json!(512)
    );
    let description = def["description"].as_str().expect("description");
    assert!(description.contains("expires 90 days"), "{description}");
    // It is not one of the five read tools, and is never listed among them.
    for stores in [false, true] {
        assert!(
            tool_defs(false, stores)
                .iter()
                .all(|def| def["name"] != json!("store_query"))
        );
    }
}

// ------------------------------------------- recall and list, both sources

/// A pair the caller's agent stored, as it is read back: its path ends in
/// `handle`.
fn stored(
    handle: &str,
    question: &str,
    tool: &str,
    arguments: Json,
    tags: &[&str],
) -> tools::StoredPair {
    tools::StoredPair::new(
        format!("stored_queries/{handle}"),
        question.to_string(),
        tool,
        arguments.as_object().expect("an object"),
        &tags.iter().map(|tag| tag.to_string()).collect::<Vec<_>>(),
    )
}

/// What `recall_queries` answers `role` over the deployment's examples and
/// `stored`, as (score, source, question) — the best `limit`.
fn recalled_over(
    metadata: &Metadata,
    role: &str,
    stored: &[tools::StoredPair],
    question: &str,
    limit: u64,
) -> Vec<(u64, String, String)> {
    let catalog = compile(metadata, &typed_catalogs()).expect("compiles");
    let view = catalog.view(role).expect("a view");
    let asked =
        tools::Recall::parse(&json!({ "arguments": { "question": question, "limit": limit } }))
            .expect("the arguments are accepted");
    tools::recall_result(&catalog.examples, view, stored, &asked)["matches"]
        .as_array()
        .expect("matches")
        .iter()
        .map(|found| {
            (
                found["score"].as_u64().expect("a score"),
                found["source"].as_str().expect("a source").to_string(),
                found["nl_query"].as_str().expect("a question").to_string(),
            )
        })
        .collect()
}

#[test]
fn recall_ranks_hand_written_first_on_a_tie() {
    let metadata = with_examples();
    // "sold dogs by category" shares three words with the dogs example, and
    // three with this pair: `sold`, `dogs`, and `by` from `order_by`.
    let pairs = [stored(
        "1",
        "Which dogs have we sold?",
        "pets_lookup",
        json!({ "where": { "status": { "_eq": "sold" } }, "order_by": { "name": "asc" } }),
        &[],
    )];
    assert_eq!(
        recalled_over(&metadata, "user", &pairs, "sold dogs by category", 3),
        [
            (3, "user".to_string(), "Which dogs do we have?".to_string()),
            (
                3,
                "agent".to_string(),
                "Which dogs have we sold?".to_string()
            ),
            (
                2,
                "analyst".to_string(),
                "Which pets have we sold?".to_string()
            ),
        ]
    );
    // The tie is broken by who wrote it before it is broken by the question:
    // a stored pair whose question sorts first still comes second.
    let pairs = [stored(
        "1",
        "A dogs question",
        "pets_by_category",
        json!({ "category": "dog" }),
        &[],
    )];
    assert_eq!(
        recalled_over(&metadata, "user", &pairs, "dogs by category", 2),
        [
            (3, "user".to_string(), "Which dogs do we have?".to_string()),
            (3, "agent".to_string(), "A dogs question".to_string()),
        ]
    );
    // Two stored pairs that tie are ordered by question, then by path.
    let pairs = [
        stored("b", "Zebra pets", "zoo", json!({}), &[]),
        stored("a", "Zebra pets", "zoo", json!({}), &[]),
        stored("c", "Aardvark pets", "zoo", json!({}), &[]),
    ];
    let answer = {
        let catalog = compile(&metadata, &typed_catalogs()).expect("compiles");
        let view = catalog.view("writer").expect("a view");
        let asked = tools::Recall::parse(&json!({ "arguments": { "question": "zoo" } }))
            .expect("the arguments are accepted");
        tools::recall_result(&catalog.examples, view, &pairs, &asked)
    };
    let paths: Vec<&str> = answer["matches"]
        .as_array()
        .expect("matches")
        .iter()
        .map(|found| found["path"].as_str().expect("a path"))
        .collect();
    assert_eq!(
        paths,
        ["stored_queries/c", "stored_queries/a", "stored_queries/b"]
    );
}

#[test]
fn a_stored_pair_can_outrank_a_hand_written_one() {
    let metadata = with_examples();
    // The question the user asked before, word for word: five shared words
    // and the whole question. No example an analyst wrote scores as much.
    let pairs = [stored(
        "1",
        "Which dogs have we sold?",
        "pets_lookup",
        json!({ "where": { "status": { "_eq": "sold" } } }),
        &["sales"],
    )];
    assert_eq!(
        recalled_over(&metadata, "user", &pairs, "Which dogs have we sold?", 2),
        [
            (
                10,
                "agent".to_string(),
                "Which dogs have we sold?".to_string()
            ),
            (4, "user".to_string(), "Which dogs do we have?".to_string()),
        ]
    );
    // What scores nothing is dropped, whoever wrote it.
    assert!(recalled_over(&metadata, "user", &pairs, "invoices overdue", 20).is_empty());
}

#[test]
fn a_stored_pair_is_served_as_the_agents_with_its_handle_for_a_path() {
    let metadata = with_examples();
    let catalog = compile(&metadata, &typed_catalogs()).expect("compiles");
    let view = catalog.view("user").expect("a view");
    let pairs = [
        stored(
            "2",
            "How many cats are pending?",
            "pets_by_category",
            json!({ "category": "cat" }),
            &[],
        ),
        stored(
            "1",
            "Which dogs have we sold?",
            "pets_lookup",
            json!({ "where": { "status": { "_eq": "sold" } } }),
            &["sales", "dogs"],
        ),
    ];
    let list = |source: Option<&str>, limit: usize| -> Vec<String> {
        tools::stored_queries_result(&catalog.examples, view, &pairs, source, limit)["queries"]
            .as_array()
            .expect("queries")
            .iter()
            .map(|query| query["path"].as_str().expect("a path").to_string())
            .collect()
    };
    // The examples in id order, then the stored pairs in the order they were
    // read in: the most recently stored first.
    assert_eq!(
        list(None, usize::MAX),
        [
            "knowledge/examples/available-pets.md",
            "knowledge/examples/dogs.md",
            "knowledge/examples/sold-pets.md",
            "stored_queries/2",
            "stored_queries/1",
        ]
    );
    // The limit cuts the whole list, the hand-written examples first.
    assert_eq!(list(None, 4).len(), 4);
    assert_eq!(list(None, 4)[3], "stored_queries/2");
    // `agent` is the stored pairs and nothing else; `user` is never one.
    assert_eq!(
        list(Some("agent"), usize::MAX),
        ["stored_queries/2", "stored_queries/1"]
    );
    assert_eq!(list(Some("agent"), 1), ["stored_queries/2"]);
    assert_eq!(
        list(Some("user"), usize::MAX),
        [
            "knowledge/examples/available-pets.md",
            "knowledge/examples/dogs.md"
        ]
    );
    assert_eq!(
        list(Some("analyst"), usize::MAX),
        ["knowledge/examples/sold-pets.md"]
    );

    // The row: the tags joined by commas, no notes, the reserved source.
    assert_eq!(
        tools::stored_queries_result(&catalog.examples, view, &pairs, Some("agent"), 2)["queries"]
            [1],
        json!({
            "nl_query": "Which dogs have we sold?",
            "tool": "pets_lookup",
            "arguments": { "where": { "status": { "_eq": "sold" } } },
            "tags": "sales,dogs",
            "source": "agent",
            "path": "stored_queries/1"
        })
    );

    // Whether a list could hold a stored pair decides whether the table is
    // read at all.
    let wants = |arguments: Json| {
        tools::Listing::parse(&json!({ "arguments": arguments }))
            .expect("the arguments are accepted")
            .wants_stored()
    };
    assert!(wants(json!({})));
    assert!(wants(json!({ "source": "" })));
    assert!(wants(json!({ "source": "agent" })));
    assert!(!wants(json!({ "source": "user" })));
    assert!(!wants(json!({ "source": "Agent" })));
}

#[test]
fn every_row_has_a_source_and_only_a_storing_role_is_told_of_the_agents() {
    let find = |defs: &[Json], name: &str| -> Json {
        defs.iter()
            .find(|def| def["name"] == json!(name))
            .expect("the tool is defined")
            .clone()
    };
    let (plain, storing) = (tool_defs(false, false), tool_defs(false, true));
    for defs in [&plain, &storing] {
        // What a match looks like does not depend on who may store.
        let recall = find(defs, "recall_queries");
        let row = &recall["outputSchema"]["properties"]["matches"]["items"];
        assert_eq!(row["properties"]["source"], json!({ "type": "string" }));
        assert_eq!(
            row["required"],
            json!([
                "nl_query",
                "tool",
                "arguments",
                "tags",
                "source",
                "path",
                "score"
            ])
        );
        let list = find(defs, "list_stored_queries");
        let row = &list["outputSchema"]["properties"]["queries"]["items"];
        assert_eq!(
            row["required"],
            json!(["nl_query", "tool", "arguments", "tags", "source", "path"])
        );
    }
    let description = |defs: &[Json]| -> String {
        find(defs, "recall_queries")["description"]
            .as_str()
            .expect("a description")
            .to_string()
    };
    let source = |defs: &[Json]| -> String {
        find(defs, "list_stored_queries")["inputSchema"]["properties"]["source"]["description"]
            .as_str()
            .expect("a description")
            .to_string()
    };
    assert_eq!(
        description(&storing),
        format!(
            "{} Examples written for this deployment have the source their file names, or \"user\"; queries you stored have the source \"agent\".",
            description(&plain)
        )
    );
    assert!(!description(&plain).contains("agent"));
    assert_eq!(
        source(&plain),
        "Only the examples from this source. An example that names none has the source \"user\"."
    );
    assert_eq!(
        source(&storing),
        "Only the examples from this source. An example that names none has the source \"user\"; a query you stored has the source \"agent\"."
    );
    // Nothing else differs between the two listings.
    for (a, b) in plain.iter().zip(&storing) {
        if a["name"] != json!("recall_queries") && a["name"] != json!("list_stored_queries") {
            assert_eq!(a, b);
        }
    }
}

#[test]
fn the_read_statement_untenanted() {
    let catalog = compile(&storing(&["user"]), &migrated("default")).expect("compiles");
    let store = catalog.store().expect("the deployment stores");
    insta::assert_snapshot!(store.read_statement());
}

#[test]
fn the_read_statement_tenanted() {
    let (metadata, catalogs) = tenanted_storing();
    let catalog = compile(&metadata, &catalogs).expect("compiles");
    let store = catalog.store().expect("the deployment stores");
    insta::assert_snapshot!(store.read_statement());
}

// ------------------------------------------------------------------ expiry

/// An engine state serving `metadata` over `catalogs`, connected to nothing:
/// enough to ask what a request would be listed and told before any
/// statement runs.
fn state_of(
    metadata: Metadata,
    catalogs: HashMap<String, Catalog>,
    unauthorized_role: Option<&str>,
) -> crate::state::SharedState {
    // A pool connects when it is first asked for a connection; nothing here
    // listens, so a statement that did run would fail rather than hang.
    let url = "postgres://nobody@127.0.0.1:1/unused";
    let runtimes = metadata
        .sources
        .iter()
        .map(|source| {
            (
                source.name.clone(),
                crate::state::SourceRuntime::Postgres {
                    url: url.to_string(),
                    pool: crate::state::make_pool(url).expect("a lazy pool"),
                    settings: Default::default(),
                },
            )
        })
        .collect();
    let engine = crate::state::Engine::compiled(metadata, catalogs, runtimes, true)
        .expect("the engine snapshot compiles");
    std::sync::Arc::new(crate::state::AppState {
        rate_limiter: Default::default(),
        call_journal: Default::default(),
        configuration: Default::default(),
        engine: tokio::sync::RwLock::new(std::sync::Arc::new(engine)),
        connectors: std::sync::Arc::new(crate::connectors::ConnectorRegistry::empty()),
        default_url: "postgres://unused".to_string(),
        unauthorized_role: unauthorized_role.map(str::to_string),
        auth: None,
        stringify_numerics: false,
        infer_function_permissions: true,
        jwt: None,
        auth_hook: None,
        http: reqwest::Client::new(),
        allowlist_enabled: false,
        subscription_permits: std::sync::Arc::new(tokio::sync::Semaphore::new(1_000)),
        subscription_poll_permits: std::sync::Arc::new(tokio::sync::Semaphore::new(16)),
        storage: std::sync::Arc::new(donat_storage::StorageRegistry::default()),
        external_base_url: String::new(),
    })
}

#[test]
fn the_sweep_waits_an_hour_unless_told_otherwise() {
    use std::time::Duration;
    assert_eq!(memory::sweep_interval(None), Duration::from_secs(3_600));
    assert_eq!(memory::sweep_interval(Some("5")), Duration::from_secs(5));
    assert_eq!(
        memory::sweep_interval(Some(" 90 ")),
        Duration::from_secs(90)
    );
    // Never a loop that does not wait.
    assert_eq!(memory::sweep_interval(Some("0")), Duration::from_secs(1));
    // What is not a number of seconds is not an instruction.
    for raw in ["", "soon", "-1", "1.5"] {
        assert_eq!(
            memory::sweep_interval(Some(raw)),
            Duration::from_secs(3_600),
            "{raw}"
        );
    }
}

#[tokio::test]
async fn the_sweep_runs_only_where_a_role_may_store() {
    let spawned = |metadata: Metadata, catalogs: HashMap<String, Catalog>| async move {
        let tasks = tokio_util::task::TaskTracker::new();
        let shutdown = tokio_util::sync::CancellationToken::new();
        memory::spawn(state_of(metadata, catalogs, None), shutdown.clone(), &tasks).await;
        let spawned = tasks.len();
        // Whatever was started stops when it is told to: the loop waits on
        // the token, and a drain does not wait out an hour.
        shutdown.cancel();
        tasks.close();
        tokio::time::timeout(std::time::Duration::from_secs(10), tasks.wait())
            .await
            .expect("the sweep stops when the deployment is stopping");
        spawned
    };
    // The context tools are published and nobody may store: no loop.
    assert_eq!(spawned(deployment(), catalogs()).await, 0);
    // No `context:` section at all: no loop.
    let mut bare = deployment();
    bare.mcp.context = None;
    bare.knowledge = Default::default();
    assert_eq!(spawned(bare, catalogs()).await, 0);
    // A role may store: one loop, and it is drainable.
    assert_eq!(spawned(storing(&["user"]), migrated("default")).await, 1);
}

// --------------------------------------------------------------- hardening

/// A session of `role`, as `subject` when there is one.
fn session(role: &str, subject: Option<&str>) -> donat_schema::Session {
    donat_schema::Session {
        role: role.to_string(),
        vars: subject
            .map(|subject| ("x-donat-user-id".to_string(), subject.to_string()))
            .into_iter()
            .collect(),
        backend_request: false,
    }
}

/// The names `tools/list` gives a session, in order.
async fn listed(state: &crate::state::SharedState, session: &donat_schema::Session) -> Vec<String> {
    crate::mcp::configured_tool_defs(state, session)
        .await
        .as_array()
        .expect("a list of tools")
        .iter()
        .map(|def| def["name"].as_str().expect("a name").to_string())
        .collect()
}

#[tokio::test]
async fn the_role_an_unauthenticated_request_runs_as_never_stores_at_request_time() {
    // The server refuses to boot on this declaration. A host that builds its
    // engine another way gets the same rule where a request is answered:
    // `user` is the role nobody-in-particular runs as, and the block names
    // it. Nothing here is connected, so a statement that ran would fail.
    let params = |arguments: Json| json!({ "arguments": arguments });
    let sold = json!({
        "nl_query": "Which pets have we sold?",
        "tool": "pets_lookup",
        "arguments": {}
    });
    let public = state_of(storing(&["user"]), migrated("default"), Some("user"));
    let user = session("user", Some("alice"));

    // It is not listed the write tool, nor told of a source it is never
    // served.
    let tools = listed(&public, &user).await;
    assert!(!tools.contains(&"store_query".to_string()), "{tools:?}");
    assert!(tools.contains(&"recall_queries".to_string()), "{tools:?}");
    let defs = crate::mcp::configured_tool_defs(&public, &user).await;
    assert!(!defs.to_string().contains("\\\"agent\\\""), "{defs}");

    // Calling it anyway is refused as a tool hidden from the role is,
    // before the arguments are looked at and before anything is written.
    let refused = memory::call(&public, &user, "store_query", &params(sold.clone()))
        .await
        .expect("the name is the engine's");
    assert_eq!(refused["isError"], json!(true));
    assert_eq!(
        refused["content"][0]["text"],
        json!("tool is not available for this role")
    );
    let refused = memory::call(&public, &user, "store_query", &params(json!({ "x": 1 })))
        .await
        .expect("the name is the engine's");
    assert_eq!(
        refused["content"][0]["text"],
        json!("tool is not available for this role")
    );

    // And the two read tools are not answered from the table: they are left
    // to the tools that read nothing.
    for name in ["recall_queries", "list_stored_queries"] {
        let arguments = json!({ "question": "pets" });
        assert!(
            memory::call(&public, &user, name, &params(arguments))
                .await
                .is_none(),
            "{name}"
        );
    }

    // The same declaration where `user` is a role a token grants: it is
    // listed the tool, and a call gets as far as the statement — which here
    // has nothing to run on, and says so without saying what.
    let private = state_of(storing(&["user"]), migrated("default"), Some("anonymous"));
    let tools = listed(&private, &user).await;
    assert_eq!(
        tools.iter().position(|name| name == "store_query"),
        Some(5),
        "{tools:?}"
    );
    let failed = memory::call(&private, &user, "store_query", &params(sold))
        .await
        .expect("the name is the engine's");
    assert_eq!(
        failed["content"][0]["text"],
        json!("the query could not be stored")
    );
    let failed = memory::call(
        &private,
        &user,
        "recall_queries",
        &params(json!({ "question": "pets" })),
    )
    .await
    .expect("a role that may store is answered where the pairs are read");
    assert_eq!(
        failed["content"][0]["text"],
        json!("stored queries could not be read")
    );
    // A role that may not store is not answered there, whoever it is.
    assert!(
        memory::call(
            &private,
            &session("viewer", Some("alice")),
            "recall_queries",
            &params(json!({ "question": "pets" })),
        )
        .await
        .is_none()
    );
    // Nor is any other tool, for anyone.
    assert!(
        memory::call(&private, &user, "describe_schema", &params(json!({})))
            .await
            .is_none()
    );
}

#[test]
fn a_full_memory_of_the_largest_pairs_is_refused_whole_and_fits_with_a_limit() {
    let metadata = with_examples();
    let catalog = compile(&metadata, &typed_catalogs()).expect("compiles");
    let view = catalog.view("user").expect("a view");
    // Two hundred pairs, each with arguments at the ceiling a store accepts.
    let filler = "x".repeat(4_000);
    let pairs: Vec<tools::StoredPair> = (0..200)
        .map(|n| {
            stored(
                &n.to_string(),
                &format!("Question {n}?"),
                "pets_lookup",
                json!({ "where": { "name": { "_eq": filler } } }),
                &[],
            )
        })
        .collect();
    let list = |source: Option<&str>, limit: usize| {
        tools::tool_result(tools::stored_queries_result(
            &catalog.examples,
            view,
            &pairs,
            source,
            limit,
        ))
    };
    // Everything at once is more than a tool result may be, and is refused
    // in the words every oversized result is: nothing is cut silently.
    let whole = list(None, usize::MAX);
    assert_eq!(whole["isError"], json!(true));
    assert_eq!(
        whole["content"][0]["text"],
        json!("tool result omitted because it exceeded 1048576 bytes")
    );
    // A limit lists the most recently stored, and fits.
    let recent = list(Some("agent"), 100);
    assert_eq!(recent["isError"], json!(false));
    assert_eq!(
        recent["structuredContent"]["queries"]
            .as_array()
            .map(Vec::len),
        Some(100)
    );
    // What recall returns is bounded by its own limit, and always fits.
    let asked =
        tools::Recall::parse(&json!({ "arguments": { "question": "question", "limit": 20 } }))
            .expect("the arguments are accepted");
    let recalled = tools::tool_result(tools::recall_result(
        &catalog.examples,
        view,
        &pairs,
        &asked,
    ));
    assert_eq!(recalled["isError"], json!(false));
    assert_eq!(
        recalled["structuredContent"]["matches"]
            .as_array()
            .map(Vec::len),
        Some(20)
    );
}

// ---------------------------------------- stored queries beside the metrics

/// `orders` and `order_item`, typed so that a cube over the lines can sum,
/// with the engine's own table for stored pairs.
fn counting_catalogs() -> HashMap<String, Catalog> {
    let typed = |name: &str, columns: &[(&str, &str)], foreign_keys: Vec<ForeignKey>| {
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
    };
    let mut tables = BTreeMap::from([
        typed(
            "orders",
            &[("id", "int4"), ("customer_id", "text"), ("status", "text")],
            vec![],
        ),
        typed(
            "order_item",
            &[
                ("id", "int4"),
                ("order_id", "int4"),
                ("quantity", "int4"),
                ("line_total", "numeric"),
            ],
            vec![foreign_key("order_id", "orders")],
        ),
    ]);
    let mut engine_tables = migrated("default")
        .remove("default")
        .expect("the engine's tables")
        .tables;
    for name in ["donat.stored_query", "donat.agent_fact"] {
        let (name, table) = engine_tables
            .remove_entry(name)
            .expect("the engine's table");
        tables.insert(name, table);
    }
    HashMap::from([(
        "default".to_string(),
        Catalog {
            tables,
            functions: BTreeMap::new(),
            enums: Default::default(),
        },
    )])
}

/// A deployment that both remembers and counts.
///
/// `staff` is told the context, may store, may query both cubes and is
/// published a tool over orders. `clerk` is told the context and may store,
/// and the `metrics:` section does not admit it. `customer` is told the
/// context and queries its own lines, and stores nothing. `guest` has the
/// metric tools and nothing else.
fn counting() -> Metadata {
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
                "table": { "schema": "public", "name": "order_item" },
                "measures": [
                    { "name": "revenue", "aggregate": "sum", "column": "line_total" },
                    { "name": "line_count", "aggregate": "count" }
                ],
                "dimensions": [{ "name": "status", "column": "order.status" }],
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
            "context": {
                "permissions": ["staff", "customer", "clerk"],
                "store_query": { "permissions": ["staff", "clerk"] }
            },
            "metrics": { "permissions": ["staff", "customer", "guest"] }
        }
    }))
    .expect("metadata deserializes");
    metadata.mcp.mark_configured();
    metadata
}

#[tokio::test]
async fn tools_list_orders_the_context_tools_store_query_the_metric_tools_then_the_published() {
    let state = state_of(counting(), counting_catalogs(), None);
    let context: Vec<String> = donat_metadata::knowledge::CONTEXT_TOOL_NAMES
        .iter()
        .map(|name| name.to_string())
        .collect();
    let metric: Vec<String> = donat_metadata::METRIC_TOOL_NAMES
        .iter()
        .map(|name| name.to_string())
        .collect();
    // `store_query`, then the facts a storing role's agent remembers.
    let store = vec![
        "store_query".to_string(),
        "remember_fact".to_string(),
        "recall_facts".to_string(),
    ];
    let published = vec!["orders_lookup".to_string()];
    let expected = |parts: &[&Vec<String>]| -> Vec<String> {
        parts.iter().flat_map(|part| part.iter().cloned()).collect()
    };
    for (role, tools) in [
        ("staff", expected(&[&context, &store, &metric, &published])),
        ("clerk", expected(&[&context, &store])),
        ("customer", expected(&[&context, &metric])),
        ("guest", expected(&[&metric])),
    ] {
        assert_eq!(
            listed(&state, &session(role, Some("alice"))).await,
            tools,
            "{role}"
        );
    }

    // Each feature changes the definitions it owns, for the roles it admits:
    // `get_context` lists a cube's kinds for every role of this deployment,
    // and only a role that stores is told of the source `agent`.
    for (role, stores) in [("staff", true), ("clerk", true), ("customer", false)] {
        let defs = crate::mcp::configured_tool_defs(&state, &session(role, Some("alice"))).await;
        let defs = defs.as_array().expect("a list of tools");
        let def = |name: &str| {
            defs.iter()
                .find(|def| def["name"] == json!(name))
                .unwrap_or_else(|| panic!("`{name}` is listed to `{role}`"))
        };
        assert_eq!(
            def("get_context")["inputSchema"]["properties"]["item_type"]["enum"],
            json!(schema_text::ItemType::names(true)),
            "{role}"
        );
        let recall = def("recall_queries")["description"]
            .as_str()
            .expect("a description");
        assert_eq!(recall.contains("\"agent\""), stores, "{role}: {recall}");
    }
}

#[tokio::test]
async fn store_query_keeps_a_query_cube_call_for_a_role_the_metrics_section_admits() {
    // Nothing here is connected: a call that passes every check reaches the
    // statement and is told it could not be stored, and a refusal is said
    // before any statement would run.
    let state = state_of(counting(), counting_catalogs(), None);
    let store = |role: &str, tool: &str, arguments: Json| {
        let state = state.clone();
        let role = role.to_string();
        let tool = tool.to_string();
        async move {
            let params = json!({ "arguments": {
                "nl_query": "What did we earn by order status?",
                "tool": tool,
                "arguments": arguments,
            } });
            let answer = memory::call(
                &state,
                &session(&role, Some("alice")),
                "store_query",
                &params,
            )
            .await
            .expect("the name is the engine's");
            assert_eq!(answer["isError"], json!(true), "{answer}");
            answer["content"][0]["text"]
                .as_str()
                .expect("a sentence")
                .to_string()
        }
    };

    // `query_cube` only reads, so a call of it is kept like a lookup is.
    let revenue =
        json!({ "cube": "order_lines", "measures": ["revenue"], "dimensions": ["status"] });
    assert_eq!(
        store("staff", "query_cube", revenue.clone()).await,
        "the query could not be stored"
    );
    assert_eq!(
        store(
            "staff",
            "query_cube",
            json!({ "cube": "baskets", "measures": ["units"] })
        )
        .await,
        "the query could not be stored"
    );

    // It is proven as a worked example that names it is, for the role that
    // calls: a measure the cube does not have, and a cube outside the role's
    // view, are refused in the words `query_cube` would answer.
    let unknown_measure = store(
        "staff",
        "query_cube",
        json!({ "cube": "order_lines", "measures": ["profit"] }),
    )
    .await;
    assert!(
        unknown_measure.starts_with("tool `query_cube` refuses these arguments for role `staff`: "),
        "{unknown_measure}"
    );
    assert!(unknown_measure.contains("profit"), "{unknown_measure}");
    assert_eq!(
        store(
            "staff",
            "query_cube",
            json!({ "cube": "margins", "measures": ["revenue"] })
        )
        .await,
        "tool `query_cube` refuses these arguments for role `staff`: Cube 'margins' not found."
    );

    // A role the `metrics:` section does not admit is not published the tool,
    // and is told so as it is told of any tool it does not hold.
    assert_eq!(
        store("clerk", "query_cube", revenue).await,
        "tool `query_cube` is not published to role `clerk`"
    );

    // The two metric tools that describe cubes say what the deployment
    // declared, as the context tools do, and are not a call to keep.
    for (tool, arguments) in [
        ("list_cubes", json!({})),
        ("describe_cube", json!({ "cube": "order_lines" })),
    ] {
        assert_eq!(
            store("staff", tool, arguments).await,
            format!(
                "tool `{tool}` is one of the engine's metric tools; name a published business tool"
            )
        );
    }

    // What the tool says of itself is what lets it be kept.
    let query_cube = crate::mcp::metrics::tool_defs()
        .into_iter()
        .find(|def| def["name"] == json!("query_cube"))
        .expect("query_cube is defined");
    assert_eq!(query_cube["annotations"]["readOnlyHint"], json!(true));
}

#[tokio::test]
async fn a_stored_query_cube_call_is_proven_again_against_the_readers_cubes() {
    let revenue =
        json!({ "cube": "order_lines", "measures": ["revenue"], "dimensions": ["status"] });
    let units = json!({ "cube": "baskets", "measures": ["units"] });
    let serves = |engine: &crate::state::Engine, role: &str, arguments: &Json| {
        let view = engine.mcp_context.view(role).expect("the role has a view");
        memory::serves_call(
            engine,
            view,
            "query_cube",
            arguments.as_object().expect("an object"),
        )
    };

    let engine = state_of(counting(), counting_catalogs(), None)
        .engine_snapshot()
        .await;
    assert!(serves(&engine, "staff", &revenue));
    assert!(serves(&engine, "staff", &units));
    // A reader whose role may query one cube and not the other.
    assert!(serves(&engine, "customer", &revenue));
    assert!(!serves(&engine, "customer", &units));
    // A reader `metrics:` does not admit is served no call of it.
    assert!(!serves(&engine, "clerk", &revenue));
    // A call the cube no longer fits is left out.
    assert!(!serves(
        &engine,
        "staff",
        &json!({ "cube": "order_lines", "measures": ["profit"] })
    ));

    // A redeploy that takes a cube from the role leaves the pair out of
    // every answer; one that takes the metric tools away leaves out them all.
    let mut narrowed = counting();
    narrowed.cubes[1].permissions.clear();
    narrowed.cubes[1].permissions.push(
        serde_json::from_value(json!({ "role": "guest", "rows": "shared" }))
            .expect("a cube permission"),
    );
    let engine = state_of(narrowed, counting_catalogs(), None)
        .engine_snapshot()
        .await;
    assert!(serves(&engine, "staff", &revenue));
    assert!(!serves(&engine, "staff", &units));

    let mut unpublished = counting();
    unpublished.mcp.metrics = None;
    let engine = state_of(unpublished, counting_catalogs(), None)
        .engine_snapshot()
        .await;
    assert!(!serves(&engine, "staff", &revenue));
    // And a call of a published lookup is unaffected by either.
    assert!(memory::serves_call(
        &engine,
        engine.mcp_context.view("staff").expect("a view"),
        "orders_lookup",
        json!({}).as_object().expect("an object"),
    ));
}
