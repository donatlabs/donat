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
