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
        tags: vec![],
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
fn an_engine_snapshot_is_refused_with_the_first_unprovable_file() {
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
        "rule:order-items: applies_to.tables names `order_item`, which role `user` cannot reach through any tool published to it"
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
    let sentences: Vec<String> = schema_text::schema_items(&view.schema)
        .into_iter()
        .map(|item| item.text)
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
    assert!(view.schema.models.is_empty());
}

// ---------------------------------------------------------------- the tools

/// Call a context tool as `role` against the compiled deployment.
fn tool_call(metadata: &Metadata, role: &str, name: &str, arguments: Json) -> Option<Json> {
    let catalog = compile(metadata, &typed_catalogs()).expect("the deployment compiles");
    call(
        metadata,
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
                "path": "knowledge/examples/dogs.md",
                "score": 3
            },
            {
                "nl_query": "Which pets have we sold?",
                "tool": "pets_lookup",
                "arguments": { "where": { "status": { "_eq": "sold" } }, "order_by": { "id": "asc" } },
                "tags": "inventory,sales",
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
