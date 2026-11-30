use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use donat_catalog::{Catalog, ColumnInfo, RelationKind, TableInfo};
use donat_metadata::Metadata;
use serde_json::json;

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

fn table(schema: &str, name: &str, columns: &[(&str, &str)]) -> (String, TableInfo) {
    (
        format!("{schema}.{name}"),
        TableInfo {
            schema: schema.to_string(),
            name: name.to_string(),
            relation_kind: RelationKind::Table,
            columns: columns
                .iter()
                .map(|(name, pg_type)| column(name, pg_type))
                .collect(),
            primary_key: vec!["id".to_string()],
            unique_keys: vec![],
            foreign_keys: vec![],
        },
    )
}

/// One database: `pet`, and the engine table when `migrated`.
fn catalog(migrated: bool) -> Catalog {
    let mut tables = BTreeMap::from([table(
        "public",
        "pet",
        &[
            ("id", "int4"),
            ("name", "text"),
            ("price", "numeric"),
            ("status", "text"),
            ("owner", "text"),
        ],
    )]);
    if migrated {
        tables.extend([table(
            "donat",
            "approval_request",
            &[("id", "uuid"), ("reason", "text"), ("not_made", "jsonb")],
        )]);
    }
    Catalog {
        enums: Default::default(),
        tables,
        functions: BTreeMap::new(),
    }
}

/// `clerk` changes pets, `manager` changes them too, `auditor` only reads.
const DATABASES: &str = "\
- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: DONAT_DATABASE_URL
  tables:
    - table: { schema: public, name: pet }
      select_permissions:
        - role: clerk
          permission: { columns: '*', filter: {} }
        - role: manager
          permission: { columns: '*', filter: {} }
        - role: auditor
          permission: { columns: '*', filter: {} }
      insert_permissions:
        - role: clerk
          permission: { columns: '*', check: {} }
      update_permissions:
        - role: clerk
          permission: { columns: '*', filter: {}, check: {} }
        - role: manager
          permission: { columns: '*', filter: {}, check: {} }
";

const QUERY_COLLECTIONS: &str = "\
- name: agent
  definition:
    queries:
      - name: SellPet
        query: |
          mutation ($id: Int!, $price: numeric!, $note: String, $count: Int, $flag: Boolean! = false) {
            update_pet_by_pk(pk_columns: {id: $id}, _set: {status: \"sold\", price: $price}) { id status }
          }
      - name: AddPet
        query: |
          mutation ($id: Int!, $name: String!) {
            insert_pet_one(object: {id: $id, name: $name, price: 1, status: \"new\"}) { id }
          }
      - name: Pets
        query: |
          query { pet { id name } }
      - name: Broken
        query: |
          mutation { no_such_root { id } }
";

const ACTIONS: &str = "\
actions:
  - name: notify_vendor
    definition:
      kind: synchronous
      type: mutation
      arguments:
        - { name: pet_id, type: Int! }
      output_type: Notified
      handler: http://127.0.0.1:9/notify
    permissions:
      - role: clerk
custom_types:
  objects:
    - name: Notified
      fields:
        - { name: ok, type: Boolean! }
";

const RULES: &str = "\
rules:
  - name: sale_needs_a_manager
    description: |
      the pet is sold at
      400 dollars or more
    parameters: { price: decimal! }
    result: bool!
    expression: \"price >= 400.00\"
  - name: basis_points_amount
    parameters: { price: decimal! }
    result: bigint!
    expression: \"1\"
  - name: two_parameters
    parameters: { price: decimal!, count: int }
    result: bool!
    expression: \"price >= 1.00\"
  - name: needs_a_note
    parameters: { note: string! }
    result: bool!
    expression: 'note == \"x\"'
";

/// Every kind of tool: a supervised saved mutation and a supervised table
/// update, an unsupervised saved mutation and insert, two reads, an action,
/// and a saved mutation of no source.
const MCP: &str = "\
tools:
  - name: sell_pet_tool
    description: Sell one pet.
    source: { saved_query: { collection: agent, query: SellPet } }
    permissions: [clerk]
    approval:
      by: [manager]
      when:
        rule: sale_needs_a_manager
        with:
          price: { arg: price }
  - name: add_pet_tool
    description: Add a pet.
    source: { saved_query: { collection: agent, query: AddPet } }
    permissions: [clerk, auditor]
  - name: pets_search
    description: List the pets.
    source: { saved_query: { collection: agent, query: Pets } }
    permissions: [clerk, auditor]
  - name: notify_vendor
    description: Tell the vendor.
    source: { action: notify_vendor }
    permissions: [clerk]
  - name: broken_tool
    description: Names nothing.
    source: { saved_query: { collection: agent, query: Broken } }
    permissions: [clerk]
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - operation: update
        name: pets_update
        description: Change pets.
        permissions: [clerk]
        approval:
          by: [manager]
      - { operation: insert, name: pets_insert, description: Add a pet., permissions: [clerk] }
      - { operation: query, name: pets_lookup, description: Search pets., permissions: [clerk, auditor] }
preview:
  permissions: [clerk]
";

/// The deployment with `files` written over it, loaded.
fn deployment(files: &[(&str, &str)]) -> Metadata {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "donat_server_supervision_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    let base = [
        ("version.yaml", "version: 3\n"),
        ("databases/databases.yaml", DATABASES),
        ("query_collections.yaml", QUERY_COLLECTIONS),
        ("actions.yaml", ACTIONS),
        ("rules.yaml", RULES),
        ("mcp.yaml", MCP),
    ];
    for (rel, content) in base.iter().chain(files) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let metadata = donat_metadata::load_metadata_dir(&root).expect("the deployment loads");
    let _ = std::fs::remove_dir_all(&root);
    metadata
}

/// `MCP` with `from` replaced by `to`; `from` must be there.
#[track_caller]
fn mcp_with(from: &str, to: &str) -> String {
    assert!(MCP.contains(from), "mcp.yaml has no {from:?}");
    MCP.replace(from, to)
}

fn compile_with(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
) -> Result<SupervisionCatalog, Vec<(&'static str, String)>> {
    let rules = crate::state::compile_rule_catalog(metadata).expect("the rules compile");
    let compiled =
        CompiledMultiSourceSchema::compile(metadata, catalogs, true).expect("the schema compiles");
    compile(metadata, catalogs, &rules, &compiled)
}

fn migrated() -> HashMap<String, Catalog> {
    HashMap::from([("default".to_string(), catalog(true))])
}

fn compiled(metadata: &Metadata) -> SupervisionCatalog {
    compile_with(metadata, &migrated()).expect("the deployment can be supervised")
}

/// Every refusal of the deployment with `files`, as `path: message`.
#[track_caller]
fn refusals(files: &[(&str, &str)]) -> Vec<String> {
    compile_with(&deployment(files), &migrated())
        .expect_err("the deployment must be refused")
        .into_iter()
        .map(|(path, message)| format!("{path}: {message}"))
        .collect()
}

/// The one refusal of the deployment with `mcp` as its `mcp.yaml`.
#[track_caller]
fn refusal(mcp: &str) -> String {
    let refusals = refusals(&[("mcp.yaml", mcp)]);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    refusals.into_iter().next().unwrap()
}

#[test]
fn every_published_tool_is_classified_by_what_a_call_of_it_does() {
    let catalog = compiled(&deployment(&[]));
    let effect = |name: &str| catalog.tool(name).expect("a published tool").effect.clone();
    let write = Effect::Write {
        source: "default".to_string(),
    };
    assert_eq!(effect("sell_pet_tool"), write);
    assert_eq!(effect("add_pet_tool"), write);
    assert_eq!(effect("pets_update"), write);
    assert_eq!(effect("pets_insert"), write);
    assert_eq!(effect("pets_search"), Effect::Reads);
    assert_eq!(effect("pets_lookup"), Effect::Reads);
    assert_eq!(effect("notify_vendor"), Effect::Action);
    assert_eq!(effect("broken_tool"), Effect::Unplannable);
    assert!(catalog.tool("no_such_tool").is_none());

    // What `tools/list` offers each role to preview, in its own order.
    let metadata = deployment(&[]);
    assert_eq!(
        catalog.previewable_tools(&metadata, "clerk"),
        [
            "sell_pet_tool",
            "add_pet_tool",
            "pets_update",
            "pets_insert"
        ]
    );
    assert_eq!(
        catalog.previewable_tools(&metadata, "auditor"),
        ["add_pet_tool"]
    );
    assert!(catalog.previews(&metadata, "clerk"));
    assert!(!catalog.previews(&metadata, "auditor"));
}

#[test]
fn a_supervised_tool_compiles_its_condition_and_who_decides() {
    let catalog = compiled(&deployment(&[]));
    let approval = catalog
        .tool("sell_pet_tool")
        .and_then(|tool| tool.approval.clone())
        .expect("sell_pet_tool is supervised");
    assert_eq!(approval.by, ["manager"]);
    assert_eq!(
        approval.condition,
        Some(Condition {
            rule: "sale_needs_a_manager".to_string(),
            bindings: vec![ConditionBinding {
                parameter: "price".to_string(),
                argument: "price".to_string(),
                default: None,
                expected: "decimal".to_string(),
                // `price` is an unconstrained numeric here: kept as written.
                places: None,
            }],
            // One line of visible text, as a table comment is served.
            description: Some("the pet is sold at 400 dollars or more".to_string()),
        })
    );
    let approval = catalog
        .tool("pets_update")
        .and_then(|tool| tool.approval.clone())
        .expect("pets_update is supervised");
    assert_eq!(approval.condition, None);
    assert!(catalog.tool("pets_insert").unwrap().approval.is_none());
    assert_eq!(catalog.approval_source(), Some("default"));

    assert_eq!(
        catalog.eligible_pairs("manager"),
        (
            vec!["sell_pet_tool".to_string(), "pets_update".to_string()],
            vec!["clerk".to_string(), "clerk".to_string()]
        )
    );
    assert_eq!(catalog.eligible_pairs("clerk"), (vec![], vec![]));
    assert_eq!(catalog.eligible_pairs("auditor"), (vec![], vec![]));
}

#[test]
fn eligibility_never_pairs_a_role_with_itself() {
    // `manager` both asks and decides; so does `lead`, composed of manager.
    // Each decides every other requester role's calls, never its own.
    let mcp = mcp_with(
        "    permissions: [clerk]\n    approval:\n      by: [manager]\n",
        "    permissions: [clerk, manager]\n    approval:\n      by: [manager, lead]\n",
    );
    let metadata = deployment(&[
        ("mcp.yaml", &mcp),
        (
            "inherited_roles.yaml",
            "- role_name: lead\n  role_set: [manager]\n",
        ),
    ]);
    let catalog = compiled(&metadata);
    let pairs = |role: &str| {
        let (tools, roles) = catalog.eligible_pairs(role);
        tools.into_iter().zip(roles).collect::<Vec<_>>()
    };
    let pair = |tool: &str, role: &str| (tool.to_string(), role.to_string());
    assert_eq!(
        pairs("manager"),
        [
            pair("sell_pet_tool", "clerk"),
            pair("sell_pet_tool", "lead"),
            pair("pets_update", "clerk"),
        ]
    );
    // `lead` is composed of `manager`, so a tool published to `manager` is
    // published to it as well; it never decides its own role's calls.
    assert_eq!(
        pairs("lead"),
        [
            pair("sell_pet_tool", "clerk"),
            pair("sell_pet_tool", "manager"),
            pair("pets_update", "clerk"),
        ]
    );
}

#[test]
fn e1_the_condition_names_a_declared_rule() {
    assert_eq!(
        refusal(&mcp_with(
            "rule: sale_needs_a_manager",
            "rule: sale_needs_manager"
        )),
        "$.mcp.approval: tool `sell_pet_tool`: approval.when names rule `sale_needs_manager`, which rules.yaml does not declare"
    );
}

#[test]
fn e2_the_condition_returns_a_boolean() {
    assert_eq!(
        refusal(&mcp_with(
            "rule: sale_needs_a_manager",
            "rule: basis_points_amount"
        )),
        "$.mcp.approval: tool `sell_pet_tool`: approval.when rule `basis_points_amount` returns bigint!; an approval condition returns bool!"
    );
}

#[test]
fn e3_every_parameter_is_bound() {
    assert_eq!(
        refusal(&mcp_with(
            "rule: sale_needs_a_manager",
            "rule: two_parameters"
        )),
        "$.mcp.approval: tool `sell_pet_tool`: approval.when does not bind parameter `count` of rule `two_parameters`"
    );
}

#[test]
fn e4_no_binding_is_left_over() {
    assert_eq!(
        refusal(&mcp_with(
            "          price: { arg: price }\n",
            "          price: { arg: price }\n          amount: { arg: price }\n",
        )),
        "$.mcp.approval: tool `sell_pet_tool`: approval.when binds `amount`, which rule `sale_needs_a_manager` does not take"
    );
}

#[test]
fn e5_a_binding_names_a_declared_variable() {
    assert_eq!(
        refusal(&mcp_with("price: { arg: price }", "price: { arg: prise }")),
        "$.mcp.approval: tool `sell_pet_tool`: approval.when binds parameter `price` to argument `prise`, which the saved query does not declare (declared: id, price, note, count, flag)"
    );
}

#[test]
fn e6_the_argument_has_the_parameters_type() {
    assert_eq!(
        refusal(&mcp_with("price: { arg: price }", "price: { arg: id }")),
        "$.mcp.approval: tool `sell_pet_tool`: argument `id` is Int!, and parameter `price` of rule `sale_needs_a_manager` is decimal!"
    );
    assert_eq!(
        refusal(&mcp_with("price: { arg: price }", "price: { arg: flag }")),
        "$.mcp.approval: tool `sell_pet_tool`: argument `flag` is Boolean!, and parameter `price` of rule `sale_needs_a_manager` is decimal!"
    );
}

#[test]
fn e7_a_nullable_argument_does_not_bind_a_required_parameter() {
    assert_eq!(
        refusal(&mcp_with(
            "        rule: sale_needs_a_manager\n        with:\n          price: { arg: price }\n",
            "        rule: needs_a_note\n        with:\n          note: { arg: note }\n",
        )),
        "$.mcp.approval: tool `sell_pet_tool`: argument `note` may be null, and parameter `note` of rule `needs_a_note` is string!"
    );
    // A non-null argument may bind a nullable parameter, and an argument the
    // query defaults is bound with its default.
    let metadata = deployment(&[(
        "mcp.yaml",
        &mcp_with(
            "        rule: sale_needs_a_manager\n        with:\n          price: { arg: price }\n",
            "        rule: two_parameters\n        with:\n          price: { arg: price }\n          count: { arg: id }\n",
        ),
    )]);
    let catalog = compiled(&metadata);
    let condition = catalog
        .tool("sell_pet_tool")
        .and_then(|tool| tool.approval.clone())
        .and_then(|approval| approval.condition)
        .expect("a condition");
    assert_eq!(condition.bindings[0].argument, "id");
    assert_eq!(condition.description, None);
}

#[test]
fn e8_the_table_is_in_the_source_the_calls_are_kept_in() {
    let refusals = compile_with(
        &deployment(&[]),
        &HashMap::from([("default".to_string(), catalog(false))]),
    )
    .expect_err("the deployment must be refused");
    assert_eq!(
        refusals,
        [(
            "$.mcp.approval",
            "approval on tool `sell_pet_tool` needs donat.approval_request in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations".to_string()
        )]
    );
    // A table migrated before the reason a person gives is refused too.
    let mut before_reason = catalog(true);
    before_reason
        .tables
        .get_mut("donat.approval_request")
        .expect("the engine table")
        .columns
        .retain(|column| column.name != "reason");
    let refusals = compile_with(
        &deployment(&[]),
        &HashMap::from([("default".to_string(), before_reason)]),
    )
    .expect_err("the deployment must be refused");
    assert_eq!(
        refusals,
        [(
            "$.mcp.approval",
            "approval on tool `sell_pet_tool` needs the column reason of donat.approval_request in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations".to_string()
        )]
    );
    // And one migrated before why an approval made nothing.
    let mut before_not_made = catalog(true);
    before_not_made
        .tables
        .get_mut("donat.approval_request")
        .expect("the engine table")
        .columns
        .retain(|column| column.name != "not_made");
    let refusals = compile_with(
        &deployment(&[]),
        &HashMap::from([("default".to_string(), before_not_made)]),
    )
    .expect_err("the deployment must be refused");
    assert_eq!(
        refusals,
        [(
            "$.mcp.approval",
            "approval on tool `sell_pet_tool` needs the column not_made of donat.approval_request in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations".to_string()
        )]
    );
    // Without a supervised tool, preview needs no table.
    let unsupervised = mcp_with(
        "    approval:\n      by: [manager]\n      when:\n        rule: sale_needs_a_manager\n        with:\n          price: { arg: price }\n",
        "",
    )
    .replace("        approval:\n          by: [manager]\n", "");
    assert!(
        compile_with(
            &deployment(&[("mcp.yaml", &unsupervised)]),
            &HashMap::from([("default".to_string(), catalog(false))]),
        )
        .is_ok()
    );
}

/// `DATABASES` with a second source, `archive`, of `kind`, tracking a table
/// `ledger` the clerk may insert into.
fn with_archive(kind: &str) -> String {
    format!(
        "{DATABASES}- name: archive\n  kind: {kind}\n  configuration:\n    connection_info:\n      database_url: {url}\n  tables:\n    - table: {{ schema: public, name: ledger }}\n      select_permissions:\n        - role: clerk\n          permission: {{ columns: '*', filter: {{}} }}\n      insert_permissions:\n        - role: clerk\n          permission: {{ columns: '*', check: {{}} }}\n        - role: manager\n          permission: {{ columns: '*', check: {{}} }}\n",
        url = if kind == "postgres" {
            "postgres://unused"
        } else {
            "':memory:'"
        }
    )
}

fn ledger_catalog() -> Catalog {
    Catalog {
        enums: Default::default(),
        tables: BTreeMap::from([
            table("public", "ledger", &[("id", "int4"), ("note", "text")]),
            table(
                "donat",
                "approval_request",
                &[("id", "uuid"), ("reason", "text"), ("not_made", "jsonb")],
            ),
        ]),
        functions: BTreeMap::new(),
    }
}

const LEDGER_TOOL: &str = "  - table: { schema: public, name: ledger }\n    operations:\n      - { operation: insert, name: ledger_insert, description: Write the ledger., permissions: [clerk], approval: { by: [manager] } }\n";

#[test]
fn e9_a_supervised_write_is_a_postgres_write() {
    let metadata = deployment(&[
        ("databases/databases.yaml", &with_archive("sqlite")),
        (
            "mcp.yaml",
            &mcp_with("preview:\n", &format!("{LEDGER_TOOL}preview:\n")),
        ),
    ]);
    let catalogs = HashMap::from([
        ("default".to_string(), catalog(true)),
        ("archive".to_string(), ledger_catalog()),
    ]);
    let refusals = compile_with(&metadata, &catalogs).expect_err("refused");
    assert_eq!(
        refusals,
        [(
            "$.mcp.approval",
            "tool `ledger_insert` writes source `archive`, which is not Postgres; a call that waits for approval is kept, and run, in Postgres".to_string()
        )]
    );
    let catalog = compile_with(
        &deployment(&[("databases/databases.yaml", &with_archive("sqlite"))]),
        &catalogs,
    )
    .expect("an unsupervised SQLite table is fine");
    assert!(catalog.tool("sell_pet_tool").is_some());
}

#[test]
fn e10_every_supervised_tool_writes_one_source() {
    let metadata = deployment(&[
        ("databases/databases.yaml", &with_archive("postgres")),
        (
            "mcp.yaml",
            &mcp_with("preview:\n", &format!("{LEDGER_TOOL}preview:\n")),
        ),
    ]);
    let catalogs = HashMap::from([
        ("default".to_string(), catalog(true)),
        ("archive".to_string(), ledger_catalog()),
    ]);
    assert_eq!(
        compile_with(&metadata, &catalogs).expect_err("refused"),
        [(
            "$.mcp.approval",
            "every tool with approval: writes one source: `sell_pet_tool` writes `default` and `ledger_insert` writes `archive`".to_string()
        )]
    );
}

#[test]
fn e11_a_tenanted_deployment_keeps_waiting_calls_in_the_tenanted_source() {
    // The metadata alone: the catalog check of tenancy is the boot's, and
    // this asks only where a waiting call is kept.
    let mut metadata = deployment(&[]);
    metadata.tenancy = serde_yaml::from_str(
        "source: archive\nvariable: X-Donat-Tenant-Id\nkey: tenant_id\nregistry:\n  table: { schema: public, name: store }\n  key: id\n  status:\n    column: status\n    serving: [active]\n",
    )
    .expect("tenancy parses");
    assert_eq!(
        compile_with(&metadata, &migrated()).expect_err("refused"),
        [(
            "$.mcp.approval",
            "tool `sell_pet_tool` writes source `default`; in a tenanted deployment a call that waits for approval is kept in the tenanted source `archive`".to_string()
        )]
    );
}

#[test]
fn e12_an_approver_could_make_the_call_themselves() {
    // `auditor` holds no update permission: neither the table update nor the
    // saved mutation's root is in its schema.
    let mcp = mcp_with(
        "    approval:\n      by: [manager]\n      when:",
        "    approval:\n      by: [auditor]\n      when:",
    )
    .replace(
        "        approval:\n          by: [manager]\n",
        "        approval:\n          by: [auditor]\n",
    );
    assert_eq!(
        refusals(&[("mcp.yaml", &mcp)]),
        [
            "$.mcp.approval: tool `sell_pet_tool`: approver role `auditor` may not make this call: mutation field `update_pet_by_pk` is not in its schema",
            "$.mcp.approval: table tool `pets_update`: approver role `auditor` may not make this call: it holds no update permission on `pet`",
        ]
    );
}

#[test]
fn e13_a_preview_role_can_preview_something() {
    assert_eq!(
        refusal(&mcp_with(
            "preview:\n  permissions: [clerk]\n",
            "preview:\n  permissions: [clerk, manager]\n",
        )),
        "$.mcp.preview: preview role `manager` is published no tool that can be previewed"
    );
    // `auditor` is published `add_pet_tool`, which can.
    let metadata = deployment(&[(
        "mcp.yaml",
        &mcp_with(
            "preview:\n  permissions: [clerk]\n",
            "preview:\n  permissions: [clerk, auditor]\n",
        ),
    )]);
    assert!(compiled(&metadata).previews(&metadata, "auditor"));
}

#[test]
fn b1_b2_the_unauthenticated_role_neither_asks_nor_decides() {
    let metadata = deployment(&[]);
    assert_eq!(
        unauthorized_approval_role(&metadata, Some("clerk")).as_deref(),
        Some(
            "tool `sell_pet_tool` waits for approval and is published to `clerk`, the role an unauthenticated request runs as; a request for approval belongs to a person"
        )
    );
    assert_eq!(
        unauthorized_approval_role(&metadata, Some("manager")).as_deref(),
        Some(
            "approval.by of tool `sell_pet_tool` admits `manager`, the role an unauthenticated request runs as; an approval is a person's decision"
        )
    );
    assert_eq!(unauthorized_approval_role(&metadata, Some("auditor")), None);
    assert_eq!(unauthorized_approval_role(&metadata, None), None);
}

#[test]
fn the_condition_binding_carries_the_querys_default() {
    // An argument the call leaves out is bound with the default the planner
    // would give its variable.
    let rules = format!(
        "{RULES}  - name: flagged\n    parameters: {{ flag: bool! }}\n    result: bool!\n    expression: \"flag\"\n"
    );
    let metadata = deployment(&[
        ("rules.yaml", &rules),
        (
            "mcp.yaml",
            &mcp_with(
                "        rule: sale_needs_a_manager\n        with:\n          price: { arg: price }\n",
                "        rule: flagged\n        with:\n          flag: { arg: flag }\n",
            ),
        ),
    ]);
    let condition = compiled(&metadata)
        .tool("sell_pet_tool")
        .and_then(|tool| tool.approval.clone())
        .and_then(|approval| approval.condition)
        .expect("a condition");
    assert_eq!(condition.bindings[0].default, Some(json!(false)));
}

/// The migrated catalog with `pet.price` of the type `pg_type`, its modifier
/// `typmod`.
fn priced(pg_type: &str, typmod: i32) -> HashMap<String, Catalog> {
    let mut catalog = catalog(true);
    let pet = catalog.tables.get_mut("public.pet").expect("pet");
    let price = pet
        .columns
        .iter_mut()
        .find(|column| column.name == "price")
        .expect("price");
    price.pg_type = pg_type.to_string();
    price.pg_typmod = typmod;
    HashMap::from([("default".to_string(), catalog)])
}

/// The places the compiled condition of `sell_pet_tool` holds `price` to.
fn places_of(catalogs: &HashMap<String, Catalog>) -> Option<u32> {
    compile_with(&deployment(&[]), catalogs)
        .expect("the deployment can be supervised")
        .tool("sell_pet_tool")
        .and_then(|tool| tool.approval.clone())
        .and_then(|approval| approval.condition)
        .expect("a condition")
        .bindings[0]
        .places
}

#[test]
fn e14_a_decimal_the_condition_reads_is_judged_as_the_call_keeps_it() {
    // numeric(10,2): a typmod of (10 << 16 | 2) + 4.
    assert_eq!(places_of(&priced("numeric", (10 << 16 | 2) + 4)), Some(2));
    assert_eq!(places_of(&priced("numeric", (12 << 16) + 4)), Some(0));
    assert_eq!(places_of(&priced("int4", -1)), Some(0));
    assert_eq!(places_of(&priced("numeric", -1)), None);
    // A column that keeps no fixed number of places cannot be judged by a
    // condition over the argument: the deployment is refused, not guessed.
    let refused = compile_with(&deployment(&[]), &priced("float8", -1))
        .expect_err("a float column is refused")
        .into_iter()
        .map(|(path, message)| format!("{path}: {message}"))
        .collect::<Vec<_>>();
    assert_eq!(
        refused,
        [
            "$.mcp.approval: tool `sell_pet_tool`: approval.when binds parameter `price` to argument `price`, and the engine cannot tell how many decimal places the call keeps of it: column `pet.price` is float8, which keeps no fixed number of decimal places. Bind it to an argument the call writes into, or compares with, a numeric or integer column"
        ]
    );
}

#[test]
fn a_value_with_more_places_than_the_call_keeps_is_refused_before_it_is_judged() {
    let condition = Condition {
        rule: "sale_needs_a_manager".to_string(),
        bindings: vec![ConditionBinding {
            parameter: "price".to_string(),
            argument: "price".to_string(),
            default: None,
            expected: "decimal".to_string(),
            places: Some(2),
        }],
        description: None,
    };
    let arguments = |price: serde_json::Value| {
        json!({ "price": price })
            .as_object()
            .cloned()
            .expect("an object")
    };
    for kept in [
        json!(420),
        json!(420.5),
        json!(420.25),
        json!("420.250"),
        json!(4.2e2),
    ] {
        assert_eq!(
            condition.kept_exactly(&arguments(kept.clone())),
            Ok(()),
            "{kept}"
        );
    }
    for lost in [
        json!(399.995),
        json!("399.995"),
        json!(1e-3),
        json!("4.2e-5"),
    ] {
        assert_eq!(
            condition.kept_exactly(&arguments(lost.clone())),
            Err("argument `price` has more decimal places than the call keeps (at most 2). Nothing was done.".to_string()),
            "{lost}"
        );
    }
    // What is not a number is the rule's to refuse.
    assert_eq!(condition.kept_exactly(&arguments(json!("four"))), Ok(()));
    assert_eq!(condition.kept_exactly(&arguments(json!(true))), Ok(()));
}

#[test]
fn decimal_places_count_what_a_number_says_after_its_point() {
    for (text, places) in [
        ("420", Some(0)),
        ("420.00", Some(0)),
        ("399.995", Some(3)),
        ("-0.5", Some(1)),
        ("+7.10", Some(1)),
        ("1.5e-3", Some(4)),
        ("1.25E1", Some(1)),
        ("125e-1", Some(1)),
        ("4.2e2", Some(0)),
        (".5", Some(1)),
        ("", None),
        (".", None),
        ("four", None),
        ("1.2.3", None),
        ("1e", None),
    ] {
        assert_eq!(decimal_places(text), places, "{text:?}");
    }
}
