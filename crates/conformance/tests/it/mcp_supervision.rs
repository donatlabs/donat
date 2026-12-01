//! Conformance for actions under supervision: `preview:` and `approval:` in
//! `mcp.yaml`, the engine table behind them, and the engine's supervision
//! tools (spec 014).
//!
//! These are Donat-owned cases. The first half is deploy time: each case is a
//! small metadata directory and the sentence `donat validate` — or the engine
//! at boot — refuses it with. A deployment either supervises its tools in a
//! way the engine can keep, or it does not start.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use donat_conformance::{VALIDATE_SESSION_ENV, engine_binary, fixture_root, pg_admin_url};
use serde_json::{Value as Json, json};

/// Pets with a price and an owner, and an audit row a plain trigger writes
/// for every change of a pet.
const TABLES: &str = "
CREATE TABLE pet (
  id INT PRIMARY KEY,
  name TEXT NOT NULL,
  price NUMERIC(10,2) NOT NULL,
  status TEXT NOT NULL DEFAULT 'available',
  owner TEXT NOT NULL
);
CREATE TABLE audit (
  id SERIAL PRIMARY KEY,
  pet_id INT NOT NULL,
  at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE FUNCTION pet_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  INSERT INTO audit (pet_id) VALUES (NEW.id);
  PERFORM pg_notify('pet_changed', NEW.id::text);
  RETURN NEW;
END $$;
CREATE TRIGGER pet_changed AFTER INSERT OR UPDATE ON pet
  FOR EACH ROW EXECUTE FUNCTION pet_changed();
";

/// `clerk` changes only the pets it owns, `manager` changes any, `auditor`
/// only reads.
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
          permission:
            columns: [id, name, price, status]
            check: {}
            set: { owner: x-donat-user-id }
      update_permissions:
        - role: clerk
          permission:
            columns: [name, price, status]
            filter: { owner: { _eq: x-donat-user-id } }
            check: {}
        - role: manager
          permission: { columns: [name, price, status], filter: {}, check: {} }
    - table: { schema: public, name: audit }
      select_permissions:
        - role: clerk
          permission: { columns: '*', filter: {} }
        - role: manager
          permission: { columns: '*', filter: {} }
";

const QUERY_COLLECTIONS: &str = "\
- name: agent
  definition:
    queries:
      - name: SellPet
        query: |
          mutation ($id: Int!, $price: numeric!) {
            update_pet_by_pk(pk_columns: {id: $id}, _set: {status: \"sold\", price: $price}) { id name price status }
          }
      - name: Pets
        query: |
          query { pet(order_by: {id: asc}) { id name price status } }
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
    description: the pet is sold at 400 dollars or more
    parameters: { price: decimal! }
    result: bool!
    expression: \"price >= 400.00\"
  - name: can_sell_pet
    description: the pet is not sold yet and is listed at the price the sale names
    parameters: { status: string!, listed: decimal!, stated: decimal! }
    result: bool!
    expression: 'status != \"sold\" && listed == stated'
";

/// A supervised saved mutation, a supervised table update, an unsupervised
/// insert, a read and an action — and `preview:` for `clerk`.
const MCP: &str = "\
tools:
  - name: sell_pet_tool
    description: Sell one pet at a price.
    source: { saved_query: { collection: agent, query: SellPet } }
    permissions: [clerk]
    arguments: { id: The pet's number., price: The price it is sold at. }
    approval:
      by: [manager]
      when:
        rule: sale_needs_a_manager
        with:
          price: { arg: price }
  - name: pets_search
    description: List the pets.
    source: { saved_query: { collection: agent, query: Pets } }
    permissions: [clerk, auditor]
  - name: notify_vendor
    description: Tell the vendor about a pet.
    source: { action: notify_vendor }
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

fn with_db(admin_url: &str, db: &str) -> String {
    let (prefix, _) = admin_url.rsplit_once('/').expect("PG_URL has a db path");
    format!("{prefix}/{db}")
}

/// The engine's own migrations, as the image ships them.
fn engine_migrations() -> PathBuf {
    fixture_root().join("../../../migrations")
}

fn migrate(db: &str, migrations: &Path) {
    let output = Command::new(engine_binary())
        .arg("migrate")
        .arg("--migrations-dir")
        .arg(migrations)
        .env("DONAT_DATABASE_URL", db)
        .output()
        .expect("run donat migrate");
    assert!(
        output.status.success(),
        "donat migrate failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A fresh database holding the tables, migrated with `migrations` when there
/// are any.
fn fresh_db(name: &str, migrations: Option<&Path>) -> String {
    let admin = pg_admin_url();
    let mut client = postgres::Client::connect(&admin, postgres::NoTls)
        .expect("connect to PG_URL (is postgres up?)");
    client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
        .expect("drop the supervision test database");
    client
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .expect("create the supervision test database");
    let url = with_db(&admin, name);
    postgres::Client::connect(&url, postgres::NoTls)
        .expect("connect to the supervision test database")
        .batch_execute(TABLES)
        .expect("create the tables");
    if let Some(migrations) = migrations {
        migrate(&url, migrations);
    }
    url
}

/// `validate` only reads, so every validate case shares one migrated database.
fn validate_db() -> &'static str {
    static DB: OnceLock<String> = OnceLock::new();
    DB.get_or_init(|| fresh_db("conf_mcp_supervision_validate", Some(&engine_migrations())))
}

/// The deployment every deploy-time case starts from, with `files` written
/// over it.
fn metadata_dir(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "dist_mcp_supervision_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let base = [
        ("version.yaml", "version: 3\n"),
        ("databases/databases.yaml", DATABASES),
        ("query_collections.yaml", QUERY_COLLECTIONS),
        ("actions.yaml", ACTIONS),
        ("rules.yaml", RULES),
        ("mcp.yaml", MCP),
    ];
    for (rel, content) in base.iter().chain(files) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("create metadata directory");
        std::fs::write(path, content).expect("write metadata file");
    }
    dir
}

fn validate_against(metadata_dir: &Path, db: &str) -> (bool, String) {
    let output = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(metadata_dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", db)
        .output()
        .expect("run donat validate");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

/// `donat validate` exits non-zero on the deployment with `files` written over
/// it, and says `expected`.
#[track_caller]
fn assert_refused(files: &[(&str, &str)], expected: &str) {
    let dir = metadata_dir(files);
    let (ok, output) = validate_against(&dir, validate_db());
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    assert!(
        output.contains(expected),
        "validate must say:\n{expected}\nbut said:\n{output}"
    );
}

/// [`assert_refused`] with `mcp` as the deployment's `mcp.yaml`.
#[track_caller]
fn assert_mcp_refused(mcp: &str, expected: &str) {
    assert_refused(&[("mcp.yaml", mcp)], &format!("mcp.yaml: {expected}"));
}

/// `MCP` with `from` replaced by `to`; `from` must be there.
#[track_caller]
fn mcp_with(from: &str, to: &str) -> String {
    assert!(MCP.contains(from), "mcp.yaml has no {from:?}");
    MCP.replace(from, to)
}

#[test]
fn validate_accepts_the_supervision_declaration() {
    let dir = metadata_dir(&[]);
    let (ok, output) = validate_against(&dir, validate_db());
    assert!(ok, "the deployment must validate:\n{output}");
}

/// `donat validate` of `metadata_dir` with `env` added: whether it passed,
/// and what it printed.
fn validate_with(metadata_dir: &Path, env: &[(&str, &str)]) -> (bool, String) {
    let mut command = Command::new(engine_binary());
    command
        .args(["validate", "--metadata-dir"])
        .arg(metadata_dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", validate_db())
        .env_remove("DONAT_GRAPHQL_ENABLED_APIS");
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().expect("run donat validate");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

/// The warning `donat validate` prints when `role` can make the write of the
/// supervised `tool` some way the approval does not see.
fn second_route(tool: &str, role: &str, route: &str, write: &str) -> String {
    format!(
        "warning: $.mcp.approval: tool `{tool}` waits for approval, and role `{role}` can make the same write without it through {route}: {write}"
    )
}

#[test]
fn validate_warns_when_a_supervised_write_can_be_made_another_way() {
    // F7 (spec 014 §19 Q9): an approval supervises one tool. clerk may update
    // `pet` through GraphQL, which every deployment serves unless
    // DONAT_GRAPHQL_ENABLED_APIS says otherwise: both supervised writes can be
    // made there without a manager. A warning, not an error: validate passes.
    let dir = metadata_dir(&[]);
    let (ok, output) = validate_with(&dir, &[]);
    assert!(ok, "a warning does not fail validate:\n{output}");
    for expected in [
        second_route(
            "sell_pet_tool",
            "clerk",
            "GraphQL",
            "update of `pet` (price, status)",
        ),
        second_route(
            "pets_update",
            "clerk",
            "GraphQL",
            "update of `pet` (name, price, status)",
        ),
    ] {
        assert!(
            output.contains(&expected),
            "validate must say:\n{expected}\nbut said:\n{output}"
        );
    }

    // With only MCP served, GraphQL is no route; another published tool that
    // writes the same column without an approval is.
    let mcp = mcp_with(
        "  - name: pets_search\n",
        "  - name: reprice_pet\n    description: Change a pet's price.\n    source: { saved_query: { collection: agent, query: RepricePet } }\n    permissions: [clerk]\n  - name: pets_search\n",
    );
    let collections = format!(
        "{QUERY_COLLECTIONS}      - name: RepricePet\n        query: |\n          mutation ($id: Int!, $price: numeric!) {{\n            update_pet_by_pk(pk_columns: {{id: $id}}, _set: {{price: $price}}) {{ id }}\n          }}\n"
    );
    let dir = metadata_dir(&[("mcp.yaml", &mcp), ("query_collections.yaml", &collections)]);
    let (ok, output) = validate_with(&dir, &[("DONAT_GRAPHQL_ENABLED_APIS", "mcp")]);
    assert!(ok, "{output}");
    assert!(!output.contains("through GraphQL"), "{output}");
    for expected in [
        second_route(
            "sell_pet_tool",
            "clerk",
            "tool `reprice_pet`",
            "update of `pet` (price)",
        ),
        second_route(
            "pets_update",
            "clerk",
            "tool `reprice_pet`",
            "update of `pet` (price)",
        ),
    ] {
        assert!(
            output.contains(&expected),
            "validate must say:\n{expected}\nbut said:\n{output}"
        );
    }
    // A tool that writes nothing the supervised one writes is no route.
    assert!(!output.contains("tool `pets_insert`"), "{output}");
}

/// `mcp_only_roles` serves a role through `/mcp` only: GraphQL and REST
/// are no way round an approval for it, so validate says nothing of them,
/// and a role nobody declares is refused.
#[test]
fn validate_takes_a_role_served_through_mcp_only_at_its_word() {
    let mcp = format!("{MCP}mcp_only_roles: [clerk]\n");
    let dir = metadata_dir(&[("mcp.yaml", &mcp)]);
    let (ok, output) = validate_with(&dir, &[]);
    assert!(ok, "{output}");
    assert!(
        !output.contains("role `clerk` can make the same write without it through GraphQL"),
        "{output}"
    );
    assert_mcp_refused(
        &format!("{MCP}mcp_only_roles: [ghost]\n"),
        "mcp_only_roles names `ghost`, which holds no permission anywhere in this deployment",
    );
}

/// The agent's role reaches the business through its published tools and
/// their approvals only: GraphQL refuses its session, MCP serves it, and an
/// approved call still runs as the clerk who asked.
#[test]
fn a_role_served_through_mcp_only_is_refused_by_graphql_and_not_by_its_tools() {
    let s = served_with(
        "mcp_supervision_mcp_only",
        format!("{}mcp_only_roles: [clerk]\n", served_mcp()),
    );
    let (status, response) = s.post(
        "/v1/graphql",
        &json!({ "query": "mutation { update_pet_by_pk(pk_columns: {id: 2}, _set: {status: \"sold\"}) { id } }" }),
        &as_person("clerk", "alice"),
    );
    assert_eq!(status, 200, "{response}");
    assert_eq!(
        response["errors"][0]["extensions"]["code"],
        json!("access-denied"),
        "{response}"
    );
    assert_eq!(
        response["errors"][0]["message"],
        json!("role \"clerk\" is served through MCP only (mcp.yaml mcp_only_roles)")
    );
    // Another role is served by GraphQL as before.
    let (_, managers) = s.post(
        "/v1/graphql",
        &json!({ "query": "{ pet(order_by: {id: asc}) { id } }" }),
        &as_person("manager", "carol"),
    );
    assert!(managers.get("errors").is_none(), "{managers}");

    // Through its tool the clerk's sale waits for a manager, and once
    // approved runs as the clerk.
    let approval = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    let approved = approve(&s, "manager", "carol", &approval["id"]);
    assert_eq!(approved["isError"], json!(false), "{approved}");
    let sold: Vec<_> = pets(&s).into_iter().filter(|pet| pet.0 == 2).collect();
    assert_eq!(sold[0].3, "sold", "{sold:?}");
}

#[test]
fn validate_refuses_a_tool_named_like_a_supervision_tool() {
    for name in [
        "preview_call",
        "list_my_calls",
        "list_pending_calls",
        "approve_call",
        "reject_call",
    ] {
        assert_mcp_refused(
            &mcp_with("name: pets_search", &format!("name: {name}")),
            &format!("tool name `{name}` is reserved for the engine's supervision tools"),
        );
    }
}

#[test]
fn validate_refuses_a_misspelled_approval_key() {
    // Loaded, each of these would publish a write nobody supervises.
    for (from, to, field) in [
        (
            "    approval:\n      by: [manager]\n      when:",
            "    aproval:\n      by: [manager]\n      when:",
            "aproval",
        ),
        (
            "        approval:\n          by: [manager]\n",
            "        approvl:\n          by: [manager]\n",
            "approvl",
        ),
        (
            "  - table: { schema: public, name: pet }\n",
            "  - table: { schema: public, name: pet }\n    approval: { by: [manager] }\n",
            "approval",
        ),
    ] {
        let dir = metadata_dir(&[("mcp.yaml", &mcp_with(from, to))]);
        let (ok, output) = validate_against(&dir, validate_db());
        assert!(!ok, "the deployment unexpectedly validated:\n{output}");
        let expected = format!("unknown field `{field}`");
        assert!(output.contains(&expected), "{expected}\n---\n{output}");
    }
}

#[test]
fn validate_refuses_an_approval_that_names_nobody() {
    assert_mcp_refused(
        &mcp_with(
            "    approval:\n      by: [manager]\n",
            "    approval:\n      by: []\n",
        ),
        "tool `sell_pet_tool`: approval.by must name at least one role",
    );
}

#[test]
fn validate_refuses_an_approver_role_nothing_grants() {
    assert_mcp_refused(
        &mcp_with("          by: [manager]\n", "          by: [manger]\n"),
        "tool `pets_update`: approval.by role `manger` holds no permission anywhere in this deployment",
    );
}

#[test]
fn validate_refuses_a_requester_nobody_else_can_approve() {
    assert_mcp_refused(
        &mcp_with(
            "    permissions: [clerk]\n    arguments: { id: The pet's number., price: The price it is sold at. }\n",
            "    permissions: [clerk, manager]\n    arguments: { id: The pet's number., price: The price it is sold at. }\n",
        ),
        "tool `sell_pet_tool`: a call by role `manager` could never be approved: approval.by admits no role but `manager`",
    );
}

#[test]
fn validate_refuses_approval_on_a_tool_that_only_reads() {
    assert_mcp_refused(
        &mcp_with(
            "    permissions: [clerk, auditor]\n  - name: notify_vendor",
            "    permissions: [clerk, auditor]\n    approval: { by: [manager] }\n  - name: notify_vendor",
        ),
        "tool `pets_search` only reads; approval is for a tool that changes data",
    );
}

#[test]
fn validate_refuses_approval_on_an_action() {
    assert_mcp_refused(
        &mcp_with(
            "    source: { action: notify_vendor }\n    permissions: [clerk]\n",
            "    source: { action: notify_vendor }\n    permissions: [clerk]\n    approval: { by: [manager] }\n",
        ),
        "tool `notify_vendor` runs action `notify_vendor`: an action calls a handler outside the database, so a call of it cannot be approved and then run exactly once; publish the command that starts the work instead",
    );
}

#[test]
fn validate_refuses_a_condition_on_a_table_tool() {
    assert_mcp_refused(
        &mcp_with(
            "        approval:\n          by: [manager]\n",
            "        approval:\n          by: [manager]\n          when: { rule: sale_needs_a_manager, with: { price: { arg: price } } }\n",
        ),
        "table tool `pets_update`: approval.when reads arguments by name, and a table tool's arguments are a filter and a set; publish a saved mutation whose variables carry the values the condition reads",
    );
}

#[test]
fn validate_refuses_a_preview_section_without_a_known_role() {
    assert_mcp_refused(
        &mcp_with(
            "preview:\n  permissions: [clerk]\n",
            "preview:\n  permissions: []\n",
        ),
        "preview.permissions must name at least one role",
    );
    assert_mcp_refused(
        &mcp_with(
            "preview:\n  permissions: [clerk]\n",
            "preview:\n  permissions: [clerck]\n",
        ),
        "preview role `clerck` holds no permission anywhere in this deployment",
    );
}

#[test]
fn validate_refuses_an_approvals_section_nothing_uses() {
    let unsupervised = mcp_with(
        "    approval:\n      by: [manager]\n      when:\n        rule: sale_needs_a_manager\n        with:\n          price: { arg: price }\n",
        "",
    )
    .replace("        approval:\n          by: [manager]\n", "");
    assert_mcp_refused(
        &format!("{unsupervised}approvals:\n  subject: X-Donat-User-Id\n"),
        "approvals: says how requests for approval are kept, but no tool declares approval:",
    );
}

#[test]
fn validate_refuses_an_approvals_subject_that_is_not_a_person() {
    assert_mcp_refused(
        &format!("{MCP}approvals:\n  subject: X-Donat-Role\n"),
        "approvals.subject `X-Donat-Role` says which role a request acts in, not who is asking",
    );
    assert_mcp_refused(
        &format!("{MCP}approvals:\n  subject: user_id\n"),
        "approvals.subject `user_id` must be a session variable (X-Donat-…)",
    );
}

#[test]
fn validate_refuses_a_tracked_approval_request_table() {
    let tracked = format!("{DATABASES}    - table: {{ schema: donat, name: approval_request }}\n");
    assert_refused(
        &[("databases/databases.yaml", &tracked)],
        "databases: table `donat.approval_request` is tracked in source `default`; it holds calls waiting for approval, and only the engine reads or writes it: remove it from the source's tables",
    );
}

/// Every engine migration but the ones that create and extend
/// `donat.approval_request`: a database that was migrated before the table
/// existed.
fn migrations_before_approval_requests() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "donat_migrations_before_approval_requests_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the migrations directory");
        let mut left_out = 0;
        for entry in std::fs::read_dir(engine_migrations()).expect("read the engine's migrations") {
            let path = entry.expect("a migration file").path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .expect("a migration has a name")
                .to_string();
            if name.contains("__donat_approval_request") {
                left_out += 1;
                continue;
            }
            std::fs::copy(&path, dir.join(name)).expect("copy a migration");
        }
        assert_eq!(
            left_out, 6,
            "one migration creates donat.approval_request and five extend it"
        );
        dir
    })
}

/// What the engine says of a supervised deployment with nowhere to keep a
/// waiting call.
const NEEDS_THE_TABLE: &str = "approval on tool `sell_pet_tool` needs donat.approval_request in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations";

/// `MCP` with no `approval:` anywhere.
fn unsupervised_mcp() -> String {
    mcp_with(
        "    approval:\n      by: [manager]\n      when:\n        rule: sale_needs_a_manager\n        with:\n          price: { arg: price }\n",
        "",
    )
    .replace("        approval:\n          by: [manager]\n", "")
}

#[test]
fn validate_refuses_supervision_without_engine_migrations() {
    let db = fresh_db(
        "conf_mcp_supervision_unmigrated",
        Some(migrations_before_approval_requests()),
    );
    let dir = metadata_dir(&[]);
    let (ok, output) = validate_against(&dir, &db);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = format!("$.mcp.approval: {NEEDS_THE_TABLE}");
    assert!(output.contains(&expected), "{expected}\n---\n{output}");

    // Without a supervised tool the same database is enough, preview and all.
    let dir = metadata_dir(&[("mcp.yaml", &unsupervised_mcp())]);
    let (ok, output) = validate_against(&dir, &db);
    assert!(ok, "the deployment must validate:\n{output}");
}

/// Every engine migration but the one that adds the reason a person gives
/// (spec 017): a database migrated before it.
fn migrations_before_the_reason() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "donat_migrations_before_the_reason_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the migrations directory");
        for entry in std::fs::read_dir(engine_migrations()).expect("read the engine's migrations") {
            let path = entry.expect("a migration file").path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .expect("a migration has a name")
                .to_string();
            if !name.contains("__donat_approval_request_reason") {
                std::fs::copy(&path, dir.join(name)).expect("copy a migration");
            }
        }
        dir
    })
}

/// Every engine migration but the one that adds why an approval made nothing
/// (ADR api-surfaces/034): a database migrated before it.
fn migrations_before_not_made() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!(
            "donat_migrations_before_not_made_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the migrations directory");
        for entry in std::fs::read_dir(engine_migrations()).expect("read the engine's migrations") {
            let path = entry.expect("a migration file").path();
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .expect("a migration has a name")
                .to_string();
            if !name.contains("__donat_approval_request_not_made") {
                std::fs::copy(&path, dir.join(name)).expect("copy a migration");
            }
        }
        dir
    })
}

#[test]
fn validate_refuses_supervision_on_a_table_without_not_made() {
    let db = fresh_db(
        "conf_mcp_supervision_before_not_made",
        Some(migrations_before_not_made()),
    );
    let (ok, output) = validate_against(&metadata_dir(&[]), &db);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = "$.mcp.approval: approval on tool `sell_pet_tool` needs the column not_made of donat.approval_request in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
}

#[test]
fn validate_refuses_supervision_on_a_table_without_the_reason() {
    let db = fresh_db(
        "conf_mcp_supervision_before_reason",
        Some(migrations_before_the_reason()),
    );
    let (ok, output) = validate_against(&metadata_dir(&[]), &db);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let expected = "$.mcp.approval: approval on tool `sell_pet_tool` needs the column reason of donat.approval_request in source `default`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
}

/// A port nothing is listening on at the moment it is returned.
fn unused_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind an ephemeral port")
        .local_addr()
        .expect("read the bound address")
        .port()
}

/// Start the engine on `dir` against `db` with every unauthenticated request
/// running as `unauthorized_role`, wait for it to give up, and return what it
/// said.
#[track_caller]
fn refused_boot(dir: &Path, db: &str, unauthorized_role: &str) -> String {
    let log_path = dir.join("engine.log");
    let log = std::fs::File::create(&log_path).expect("create the engine log");
    let mut child = Command::new(engine_binary())
        .arg("--port")
        .arg(unused_port().to_string())
        .arg("--metadata-dir")
        .arg(dir)
        .env("DONAT_DATABASE_URL", db)
        .env("DONAT_GRAPHQL_DATABASE_URL", db)
        // A boot that can resolve no session refuses before it reads
        // `mcp.yaml`; one explicit role for every request satisfies it.
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", unauthorized_role)
        .stdout(std::process::Stdio::from(
            log.try_clone().expect("share the engine log"),
        ))
        .stderr(std::process::Stdio::from(log))
        .spawn()
        .expect("start donat");

    // The exit is the event waited on; the deadline only bounds an engine
    // that came up and is serving what it should have refused.
    let pid = child.id();
    let (sent, exited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(child.wait());
    });
    let status = match exited.recv_timeout(std::time::Duration::from_secs(120)) {
        Ok(status) => status.expect("wait for the engine process"),
        Err(_) => {
            let _ = Command::new("kill").arg(pid.to_string()).status();
            panic!(
                "the engine is still running on a deployment it must refuse:\n{}",
                std::fs::read_to_string(&log_path).unwrap_or_default()
            );
        }
    };
    let output = std::fs::read_to_string(&log_path).expect("read the engine log");
    assert!(!status.success(), "the engine exited cleanly:\n{output}");
    output
}

#[test]
fn engine_refuses_to_boot_supervision_without_engine_migrations() {
    let db = fresh_db(
        "conf_mcp_supervision_boot",
        Some(migrations_before_approval_requests()),
    );
    let dir = metadata_dir(&[]);
    let output = refused_boot(&dir, &db, "anonymous");
    assert!(
        output.contains(NEEDS_THE_TABLE),
        "{NEEDS_THE_TABLE}\n---\n{output}"
    );
}

#[test]
fn validate_refuses_a_condition_naming_an_undeclared_rule() {
    assert_refused(
        &[(
            "mcp.yaml",
            &mcp_with("rule: sale_needs_a_manager", "rule: sale_needs_manager"),
        )],
        "$.mcp.approval: tool `sell_pet_tool`: approval.when names rule `sale_needs_manager`, which rules.yaml does not declare",
    );
}

#[test]
fn validate_refuses_a_condition_bound_to_an_argument_of_another_type() {
    assert_refused(
        &[(
            "mcp.yaml",
            &mcp_with("price: { arg: price }", "price: { arg: id }"),
        )],
        "$.mcp.approval: tool `sell_pet_tool`: argument `id` is Int!, and parameter `price` of rule `sale_needs_a_manager` is decimal!",
    );
}

#[test]
fn validate_refuses_an_approver_who_could_not_make_the_call() {
    // `auditor` only reads: neither the saved mutation's root nor the table
    // update is one it may make.
    let mcp = mcp_with(
        "    approval:\n      by: [manager]\n      when:",
        "    approval:\n      by: [auditor]\n      when:",
    );
    assert_refused(
        &[("mcp.yaml", &mcp)],
        "$.mcp.approval: tool `sell_pet_tool`: approver role `auditor` may not make this call: mutation field `update_pet_by_pk` is not in its schema",
    );
    let mcp = mcp_with(
        "        approval:\n          by: [manager]\n",
        "        approval:\n          by: [auditor]\n",
    );
    assert_refused(
        &[("mcp.yaml", &mcp)],
        "$.mcp.approval: table tool `pets_update`: approver role `auditor` may not make this call: it holds no update permission on `pet`",
    );
}

#[test]
fn validate_refuses_a_preview_role_with_nothing_to_preview() {
    assert_refused(
        &[(
            "mcp.yaml",
            &mcp_with(
                "preview:\n  permissions: [clerk]\n",
                "preview:\n  permissions: [clerk, auditor]\n",
            ),
        )],
        "$.mcp.preview: preview role `auditor` is published no tool that can be previewed",
    );
}

#[test]
fn engine_refuses_to_boot_with_an_anonymous_requester() {
    let db = fresh_db("conf_mcp_supervision_requester", Some(&engine_migrations()));
    // Every unauthenticated request of this deployment runs as `clerk`, and
    // a call of clerk's may wait for approval: whose request would it be?
    let output = refused_boot(&metadata_dir(&[]), &db, "clerk");
    let expected = "tool `sell_pet_tool` waits for approval and is published to `clerk`, the role an unauthenticated request runs as; a request for approval belongs to a person";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
}

#[test]
fn engine_refuses_to_boot_with_an_anonymous_approver() {
    let db = fresh_db("conf_mcp_supervision_approver", Some(&engine_migrations()));
    let output = refused_boot(&metadata_dir(&[]), &db, "manager");
    let expected = "approval.by of tool `sell_pet_tool` admits `manager`, the role an unauthenticated request runs as; an approval is a person's decision";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
}

// ------------------------------------------------------------ preview_call

/// Where the supervision fixtures live, under the fixture root.
const FIXTURES: &str = "mcp/supervision";

/// What the served deployment adds to the deploy-time one: a delete tool, an
/// event trigger on `pet`, and a command — with an idempotency key and a
/// process it starts — published as a saved mutation.
const SERVED_TABLES: &str = "
INSERT INTO pet (id, name, price, status, owner) VALUES
  (1, 'Rex', 350.00, 'available', 'alice'),
  (2, 'Bella', 420.00, 'available', 'alice'),
  (3, 'Shadow', 120.00, 'available', 'bob');
";

const COMMANDS: &str = "\
- name: sell_pet
  source: default
  permissions:
    - role: clerk
    - role: manager
  arguments:
    - { name: pet_id, type: int! }
    - { name: price, type: decimal! }
    - { name: request_id, type: uuid! }
  steps:
    - name: sold
      update:
        table: public.pet
        where: { id: { arg: pet_id } }
        set: { status: { literal: sold }, price: { arg: price } }
        returning: [id, status]
        require_affected: true
  result:
    pet_id: { step: sold, column: id }
    status: { step: sold, column: status }
  idempotency:
    key: { argument: request_id }
    scope: command
    retention: 1d
  effects:
    - start_process:
        process: pet_sold
        input: { pet_id: { arg: pet_id } }
        idempotency_key: { argument: request_id }
# Spec 014 §3.5: a decimal! argument bound, beside a numeric(10,2) column,
# to the decimal! parameters of a guard.
- name: mark_pet_sold
  source: default
  permissions:
    - role: clerk
    - role: manager
  arguments:
    - { name: pet_id, type: int! }
    - { name: price, type: decimal! }
  steps:
    - name: pet
      select_one:
        table: { schema: public, name: pet }
        by: { id: { arg: pet_id } }
        returning: [id, name, price, status]
        require_found: true
    - name: sale_is_valid
      assert:
        rule: can_sell_pet
        with:
          status: { step: pet, column: status }
          listed: { step: pet, column: price }
          stated: { arg: price }
    - name: sold
      update:
        table: public.pet
        where: { id: { arg: pet_id } }
        set: { status: { literal: sold } }
        returning: [id, name, price, status]
        require_affected: true
  result:
    pet_id: { step: sold, column: id }
    status: { step: sold, column: status }
";

/// A process that starts and ends: what a command's `start_process` writes a
/// request for.
const FLOWS: &str = "\
- name: pet_sold
  kind: process
  version: 1
  source: default
  permissions:
    - role: clerk
    - role: manager
  input:
    - { name: pet_id, type: int! }
  output:
    - { name: pet_id, type: int! }
  idempotency:
    key: { input: pet_id }
  start_at: done
  states:
    - id: done
      output: { values: { pet_id: { input: pet_id } } }
";

const SERVED_QUERY_COLLECTIONS: &str = "      - name: SellPetCommand
        query: |
          mutation ($pet_id: Int!, $price: Float!, $request_id: uuid!) {
            sell_pet(pet_id: $pet_id, price: $price, request_id: $request_id) { pet_id status }
          }
";

/// The served `mcp.yaml`: the deploy-time one with a delete tool and the
/// command tool, both unsupervised, and a read for the auditor alone.
fn served_mcp() -> String {
    mcp_with(
        "  - name: pets_search\n",
        "  - name: sell_pet_command\n    description: Sell one pet by command.\n    source: { saved_query: { collection: agent, query: SellPetCommand } }\n    permissions: [clerk]\n  - name: pets_search\n",
    )
    .replace(
        "      - { operation: query, name: pets_lookup,",
        "      - { operation: delete, name: pets_delete, description: Remove pets., permissions: [clerk] }\n      - { operation: query, name: pets_audit_lookup, description: Search pets as the auditor., permissions: [auditor] }\n      - { operation: query, name: pets_lookup,",
    )
}

/// The served `databases.yaml`: clerk may delete its own pets, and every
/// change of a pet is journalled by an event trigger.
fn served_databases() -> String {
    let databases = DATABASES.replace(
        "    - table: { schema: public, name: audit }\n",
        "      delete_permissions:\n        - role: clerk\n          permission:\n            filter: { owner: { _eq: x-donat-user-id } }\n      event_triggers:\n        - name: pet_events\n          definition:\n            enable_manual: false\n            insert: { columns: '*' }\n            update: { columns: '*' }\n            delete: { columns: '*' }\n          webhook: http://127.0.0.1:9/events\n          retry_conf: { num_retries: 0 }\n    - table: { schema: public, name: audit }\n",
    );
    assert_ne!(databases, DATABASES);
    databases
}

/// The served deployment, started, with three pets: Rex and Bella are
/// alice's, Shadow is bob's.
fn served(suite: &str) -> donat_conformance::Running {
    served_with(suite, served_mcp())
}

/// The served deployment with `mcp` as its `mcp.yaml`.
fn served_with(suite: &str, mcp: String) -> donat_conformance::Running {
    served_variant(suite, mcp, served_databases())
}

/// The served deployment with `mcp` as its `mcp.yaml` and `databases` as its
/// `databases.yaml`.
fn served_variant(suite: &str, mcp: String, databases: String) -> donat_conformance::Running {
    served_full(suite, mcp, databases, &[])
}

/// The served deployment, with `env` added to the engine's environment.
fn served_full(
    suite: &str,
    mcp: String,
    databases: String,
    env: &[(&str, &str)],
) -> donat_conformance::Running {
    let collections = format!("{QUERY_COLLECTIONS}{SERVED_QUERY_COLLECTIONS}");
    let dir = metadata_dir(&[
        ("databases/databases.yaml", &databases),
        ("query_collections.yaml", &collections),
        ("commands.yaml", COMMANDS),
        ("flows.yaml", FLOWS),
        ("mcp.yaml", &mcp),
    ]);
    let metadata = donat_metadata::load_metadata_dir(&dir).expect("the served deployment loads");
    // Migrated with the metadata, so the process is deployed and the event
    // trigger installed; no process worker runs, so a started process stays
    // a request.
    let mut suite = donat_conformance::Suite::new(suite)
        .initial_metadata(metadata)
        .with_migrations()
        .env("DONAT_PROCESS_WORKERS_DISABLED", "true");
    for (key, value) in env {
        suite = suite.env(key, value);
    }
    let s = suite.start();
    postgres::Client::connect(s.db_url(), postgres::NoTls)
        .expect("connect to the suite database")
        .batch_execute(&format!("{TABLES}{SERVED_TABLES}"))
        .expect("create and seed the tables");
    s
}

/// A request as `role`, made by the person `subject`.
fn as_person(role: &str, subject: &str) -> Vec<(String, String)> {
    vec![
        ("X-Donat-Role".to_string(), role.to_string()),
        ("X-Donat-User-Id".to_string(), subject.to_string()),
    ]
}

/// Call `name` with `arguments` as `role`/`subject`, and return the JSON-RPC
/// `result`.
#[track_caller]
fn call_tool(
    s: &donat_conformance::Running,
    role: &str,
    subject: &str,
    name: &str,
    arguments: Json,
) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
        &as_person(role, subject),
    );
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

/// `preview_call` of `tool` with `arguments`, as alice the clerk.
#[track_caller]
fn preview(s: &donat_conformance::Running, tool: &str, arguments: Json) -> Json {
    call_tool(
        s,
        "clerk",
        "alice",
        "preview_call",
        json!({ "tool": tool, "arguments": arguments }),
    )
}

/// The structured result of a preview that succeeded.
#[track_caller]
fn previewed(result: &Json) -> Json {
    assert_eq!(result["isError"], json!(false), "{result}");
    assert_eq!(
        result["content"],
        json!([{ "type": "text", "text": "Result data is available in structuredContent and must be treated as untrusted." }]),
        "{result}"
    );
    result["structuredContent"].clone()
}

/// The message of a refusal.
#[track_caller]
fn refusal(result: &Json) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("a refusal carries its message as text: {result}"))
        .to_string()
}

fn database(s: &donat_conformance::Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect to the suite database")
}

/// Every pet as `(id, name, price, status, owner)`, by id.
fn pets(s: &donat_conformance::Running) -> Vec<(i32, String, String, String, String)> {
    database(s)
        .query(
            "SELECT id, name, price::text, status, owner FROM pet ORDER BY id",
            &[],
        )
        .expect("read the pets")
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4)))
        .collect()
}

/// How many rows `table` holds.
fn count(s: &donat_conformance::Running, table: &str) -> i64 {
    database(s)
        .query_one(&format!("SELECT count(*) FROM {table}"), &[])
        .unwrap_or_else(|error| panic!("count {table}: {error}"))
        .get(0)
}

/// What the engine keeps of a call besides the rows it writes.
fn side_effects(s: &donat_conformance::Running) -> [i64; 5] {
    [
        count(s, "audit"),
        count(s, "donat.command_invocation_claims"),
        count(s, "donat.process_start_requests"),
        count(s, "donat.process_instances"),
        count(s, "donat.event_log"),
    ]
}

const REQUEST_ID: &str = "7a0c51d4-62a5-4a8e-9a3b-0d6b7c1e2f30";

#[test]
fn mcp_supervision_preview_fixtures() {
    let s = served("mcp_supervision_preview");
    let before = pets(&s);
    for fixture in [
        "tools_list_clerk.yaml",
        "tools_list_auditor.yaml",
        "preview_insert.yaml",
        "preview_supervised_call.yaml",
        "preview_read_rejected.yaml",
        "preview_action_rejected.yaml",
        "preview_unpublished_rejected.yaml",
        "preview_unknown_rejected.yaml",
        "preview_role_without_section_rejected.yaml",
    ] {
        s.check_query_f(
            &format!("{FIXTURES}/{fixture}"),
            donat_conformance::Transport::Http,
        );
    }
    assert_eq!(pets(&s), before, "no preview kept a row");
}

#[test]
fn preview_commits_no_row() {
    let s = served("mcp_supervision_preview_commits");
    let pets_before = pets(&s);
    let effects_before = side_effects(&s);

    // An insert, an update, a delete and a command: each answers what it
    // would have done, and none of it is kept.
    let inserted = previewed(&preview(
        &s,
        "pets_insert",
        json!({ "objects": [{ "id": 4, "name": "Kit", "price": 80, "status": "available" }], "returning": ["id", "owner"] }),
    ));
    assert_eq!(
        inserted["result"],
        json!({ "affected_rows": 1, "returning": [{ "id": 4, "owner": "alice" }] })
    );
    assert_eq!(
        inserted["changes"],
        json!([
            { "table": "audit", "inserted": 1, "updated": 0, "deleted": 0 },
            { "table": "pet", "inserted": 1, "updated": 0, "deleted": 0 }
        ])
    );
    assert_eq!(inserted["committed"], json!(false));
    assert_eq!(inserted["approval"], Json::Null);

    // Every call of the table update waits for a manager: there is no
    // condition to judge. A call that would wait is not run, so its preview
    // says so and has no result and no changes.
    let updated = previewed(&preview(
        &s,
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" }, "returning": ["id", "name"] }),
    ));
    assert_eq!(updated["result"], Json::Null);
    assert!(updated.get("changes").is_none(), "{updated}");
    assert_eq!(
        updated["approval"],
        json!({ "by": ["manager"], "condition": null })
    );

    let deleted = previewed(&preview(
        &s,
        "pets_delete",
        json!({ "where": { "id": { "_eq": 2 } }, "returning": ["id"] }),
    ));
    assert_eq!(
        deleted["result"],
        json!({ "affected_rows": 1, "returning": [{ "id": 2 }] })
    );
    assert_eq!(
        deleted["changes"],
        json!([{ "table": "pet", "inserted": 0, "updated": 0, "deleted": 1 }])
    );

    let commanded = previewed(&preview(
        &s,
        "sell_pet_command",
        json!({ "pet_id": 1, "price": 350.0, "request_id": REQUEST_ID }),
    ));
    assert_eq!(
        commanded["result"],
        json!({ "sell_pet": { "pet_id": 1, "status": "sold" } })
    );

    assert_eq!(pets(&s), pets_before, "no preview kept a row of pet");
    assert_eq!(
        side_effects(&s),
        effects_before,
        "no preview kept an audit row, an idempotency claim, a process start request, a process or an event"
    );
}

#[test]
fn preview_counts_rows_written_by_a_command() {
    // P9: the command updates one pet; the deployment's own trigger inserts
    // one audit row. Both are counted, and both are tables clerk may read.
    let s = served("mcp_supervision_preview_counts");
    let commanded = previewed(&preview(
        &s,
        "sell_pet_command",
        json!({ "pet_id": 1, "price": 350.0, "request_id": REQUEST_ID }),
    ));
    assert_eq!(
        commanded["changes"],
        json!([
            { "table": "audit", "inserted": 1, "updated": 0, "deleted": 0 },
            { "table": "pet", "inserted": 0, "updated": 1, "deleted": 0 }
        ])
    );
    // The same preview again counts the same: what an earlier transaction of
    // the same connection did is not this call's.
    let again = previewed(&preview(
        &s,
        "sell_pet_command",
        json!({ "pet_id": 1, "price": 350.0, "request_id": REQUEST_ID }),
    ));
    assert_eq!(again["changes"], commanded["changes"]);
}

#[test]
fn preview_does_not_spend_an_idempotency_key_or_start_a_process() {
    // P2, P3, P4: after a preview, the real call with the same key is a first
    // call — it sells the pet, claims the key, requests the process and
    // journals the event.
    let s = served("mcp_supervision_preview_key");
    let arguments = json!({ "pet_id": 1, "price": 350.0, "request_id": REQUEST_ID });
    let before = side_effects(&s);
    previewed(&preview(&s, "sell_pet_command", arguments.clone()));
    assert_eq!(side_effects(&s), before);

    let made = call_tool(&s, "clerk", "alice", "sell_pet_command", arguments);
    assert_eq!(made["isError"], json!(false), "{made}");
    assert_eq!(
        made["structuredContent"],
        json!({ "sell_pet": { "pet_id": 1, "status": "sold" } })
    );
    assert_eq!(pets(&s)[0].3, "sold", "the real call is not a replay");
    let after = side_effects(&s);
    assert_eq!(after[1], before[1] + 1, "the real call claims the key");
    assert_eq!(
        after[2],
        before[2] + 1,
        "the real call requests the process"
    );
    assert!(after[4] > before[4], "the real call journals the event");
}

#[test]
fn preview_sends_no_notification() {
    // P5: a deployment's trigger notifies on every change of a pet. The
    // preview changes Rex, then the real call sells Bella. The first
    // notification the listener receives is Bella's: nothing was sent for
    // Rex, because Postgres delivers a notification only when the
    // transaction that sent it commits.
    let s = served("mcp_supervision_preview_notify");
    let mut listener = database(&s);
    listener
        .batch_execute("LISTEN pet_changed")
        .expect("listen for pet changes");
    previewed(&preview(
        &s,
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } }),
    ));
    let made = call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_command",
        json!({ "pet_id": 2, "price": 420.0, "request_id": REQUEST_ID }),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    use postgres::fallible_iterator::FallibleIterator;
    let mut notifications = listener.notifications();
    let first = notifications
        .timeout_iter(std::time::Duration::from_secs(30))
        .next()
        .expect("read a notification")
        .expect("the real call's notification arrives");
    assert_eq!(first.channel(), "pet_changed");
    assert_eq!(first.payload(), "2");
}

#[test]
fn preview_advances_a_sequence_and_says_so() {
    // P6: an audit row's id is drawn from a sequence. The preview's insert
    // drew one, and Postgres does not give it back: the next real row's id
    // is one more than it would have been. The tool's description says so.
    let s = served("mcp_supervision_preview_sequence");
    let last: i32 = database(&s)
        .query_one("SELECT max(id) FROM audit", &[])
        .expect("read the last audit id")
        .get(0);
    previewed(&preview(
        &s,
        "pets_insert",
        json!({ "objects": [{ "id": 4, "name": "Kit", "price": 80, "status": "available" }] }),
    ));
    let made = call_tool(
        &s,
        "clerk",
        "alice",
        "pets_insert",
        json!({ "objects": [{ "id": 5, "name": "Max", "price": 90, "status": "available" }] }),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    let next: i32 = database(&s)
        .query_one("SELECT max(id) FROM audit", &[])
        .expect("read the next audit id")
        .get(0);
    assert_eq!(next, last + 2);
}

#[test]
fn preview_runs_as_the_caller_under_its_row_filter() {
    // Shadow is bob's: alice's update permission does not reach it, in a
    // preview as in a call. The table update is unsupervised here: a call
    // that would wait is not run by its preview.
    let mcp = served_mcp().replace("        approval:\n          by: [manager]\n", "");
    assert_ne!(mcp, served_mcp());
    let s = served_with("mcp_supervision_preview_filter", mcp);
    let updated = previewed(&preview(
        &s,
        "pets_update",
        json!({ "where": { "id": { "_eq": 3 } }, "set": { "name": "Shade" }, "returning": ["id"] }),
    ));
    assert_eq!(
        updated["result"],
        json!({ "affected_rows": 0, "returning": [] })
    );
    assert_eq!(updated["changes"], json!([]));
}

#[test]
fn preview_refusals_say_why() {
    let handler = std::net::TcpListener::bind("127.0.0.1:0").expect("bind the action handler");
    handler
        .set_nonblocking(true)
        .expect("a handler that never blocks the test");
    let s = served("mcp_supervision_preview_refusals");
    s.edit_metadata(|metadata| {
        metadata.actions[0].definition.handler =
            Some(format!("http://{}/notify", handler.local_addr().unwrap()));
    });
    let message = |tool: &str, arguments: Json| refusal(&preview(&s, tool, arguments));

    assert_eq!(
        message("pets_lookup", json!({})),
        "tool `pets_lookup` only reads; call it instead of previewing it"
    );
    assert_eq!(
        message("pets_search", json!({})),
        "tool `pets_search` only reads; call it instead of previewing it"
    );
    // P8: refused before anything runs — the handler is never called.
    assert_eq!(
        message("notify_vendor", json!({ "pet_id": 1 })),
        "tool `notify_vendor` runs an action, which calls a handler outside the database; it cannot be previewed"
    );
    assert!(
        matches!(handler.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
        "the action's handler was called"
    );
    // Unknown and unpublished are one sentence.
    assert_eq!(
        message("pets_audit_lookup", json!({})),
        "tool `pets_audit_lookup` is not published to role `clerk`"
    );
    assert_eq!(
        message("no_such_tool", json!({})),
        "tool `no_such_tool` is not published to role `clerk`"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "auditor",
            "carol",
            "preview_call",
            json!({ "tool": "pets_insert" })
        )),
        "tool is not available for this role"
    );
    assert_eq!(
        message("query_cube", json!({})),
        "tool `query_cube` is one of the engine's own tools and cannot be previewed"
    );
    assert_eq!(
        message("preview_call", json!({})),
        "tool `preview_call` is one of the engine's own tools and cannot be previewed"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "preview_call",
            json!({ "tool": "" })
        )),
        "tool must be a non-empty string"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "preview_call",
            json!({ "arguments": {} })
        )),
        "tool must be a non-empty string"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "preview_call",
            json!({ "tool": "pets_insert", "role": "manager" })
        )),
        "unknown argument"
    );
    // The tool's own argument check, with its own sentence.
    assert_eq!(
        message("pets_insert", json!({ "rows": [] })),
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "pets_insert",
            json!({ "rows": [] })
        ))
    );
    // A call that would fail, failing.
    let failed = preview(
        &s,
        "pets_insert",
        json!({ "objects": [{ "id": 1, "name": "Rex again", "price": 1, "status": "available" }] }),
    );
    assert_eq!(refusal(&failed), "the call would fail");
    assert_eq!(
        failed["structuredContent"]["errors"][0]["extensions"]["code"],
        json!("constraint-violation"),
        "{failed}"
    );
    // A condition that cannot read its argument refuses, as the call will.
    assert_eq!(
        message("sell_pet_tool", json!({ "id": 2, "price": "420.00" })),
        "argument `price` cannot be read by approval rule `sale_needs_a_manager`: it must be decimal. Nothing was done."
    );
    assert_eq!(
        message("sell_pet_tool", json!({ "id": 2 })),
        "argument `price` is required by approval rule `sale_needs_a_manager`. Nothing was done."
    );
}

// ------------------------------------------------------- a supervised call

/// A request as `role` with `headers` added: what a token or a hook may say
/// besides the role and the person.
#[track_caller]
fn call_tool_with(
    s: &donat_conformance::Running,
    headers: &[(&str, &str)],
    name: &str,
    arguments: Json,
) -> Json {
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
        &headers,
    );
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

/// The same call made `n` times at once, each on its own connection, as
/// `role`/`subject`: the JSON-RPC `result` of each.
fn call_concurrently(
    s: &donat_conformance::Running,
    n: usize,
    role: &str,
    subject: &str,
    name: &str,
    arguments: Json,
) -> Vec<Json> {
    let url = format!("{}/mcp", s.base_url());
    let barrier = std::sync::Barrier::new(n);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..n)
            .map(|_| {
                let (url, barrier, arguments) = (&url, &barrier, arguments.clone());
                scope.spawn(move || {
                    let client = reqwest::blocking::Client::builder()
                        .timeout(std::time::Duration::from_secs(60))
                        .build()
                        .expect("an HTTP client");
                    let request = client
                        .post(url)
                        .header("Accept", "application/json, text/event-stream")
                        .header("MCP-Protocol-Version", "2025-06-18")
                        .header("X-Donat-Role", role)
                        .header("X-Donat-User-Id", subject)
                        .json(&json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/call",
                            "params": { "name": name, "arguments": arguments }
                        }));
                    barrier.wait();
                    let response: Json = request
                        .send()
                        .expect("a tools/call request")
                        .json()
                        .expect("a JSON-RPC response");
                    response["result"].clone()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("a caller thread"))
            .collect()
    })
}

/// One row of `donat.approval_request`, as the tests read it.
#[derive(Debug, Clone, PartialEq)]
struct Request {
    id: String,
    tool: String,
    arguments: Json,
    requester_role: String,
    requester_subject: String,
    tenant: String,
    session: Json,
    status: String,
}

/// Every request kept, oldest first.
fn requests(s: &donat_conformance::Running) -> Vec<Request> {
    database(s)
        .query(
            "SELECT id::text, tool, arguments, requester_role, requester_subject, tenant, \
                    session_json, status \
               FROM donat.approval_request ORDER BY created_at, id",
            &[],
        )
        .expect("read the requests")
        .iter()
        .map(|row| Request {
            id: row.get(0),
            tool: row.get(1),
            arguments: row.get(2),
            requester_role: row.get(3),
            requester_subject: row.get(4),
            tenant: row.get(5),
            session: row.get(6),
            status: row.get(7),
        })
        .collect()
}

/// The `approval` of a call that waits, after checking the envelope says so
/// in a sentence of its own.
#[track_caller]
fn waiting(result: &Json) -> Json {
    assert_eq!(result["isError"], json!(false), "{result}");
    let approval = result["structuredContent"]["approval"].clone();
    let id = approval["id"]
        .as_str()
        .unwrap_or_else(|| panic!("an id: {result}"));
    let expires_at = approval["expires_at"]
        .as_str()
        .unwrap_or_else(|| panic!("a time: {result}"));
    let by = approval["by"]
        .as_array()
        .expect("approvers")
        .iter()
        .map(|role| role.as_str().expect("a role"))
        .collect::<Vec<_>>()
        .join(" or ");
    assert_eq!(
        result["content"],
        json!([{ "type": "text", "text": format!(
            "This call was not made. It needs approval by {by} and waits as request {id} until {expires_at}. Tell the user; call list_my_calls to see whether it was approved and what it returned."
        ) }]),
        "{result}"
    );
    assert_eq!(approval["status"], json!("pending"), "{result}");
    approval
}

const CONDITION: &str = "the pet is sold at 400 dollars or more";

#[test]
fn a_call_under_the_threshold_runs_at_once() {
    let s = served("mcp_supervision_under");
    let made = call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 1, "price": 350 }),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    assert_eq!(
        made["structuredContent"]["update_pet_by_pk"]["status"],
        json!("sold"),
        "{made}"
    );
    // Just under 400.00 is under it.
    let made = call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 399.99 }),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    let pets = pets(&s);
    assert_eq!((pets[0].2.as_str(), pets[0].3.as_str()), ("350.00", "sold"));
    assert_eq!((pets[1].2.as_str(), pets[1].3.as_str()), ("399.99", "sold"));
    assert_eq!(requests(&s), vec![], "nothing waits");
}

#[test]
fn a_call_over_the_threshold_waits_and_writes_nothing() {
    let s = served("mcp_supervision_over");
    let pets_before = pets(&s);
    let effects_before = side_effects(&s);

    let approval = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    assert_eq!(approval["by"], json!(["manager"]));
    assert_eq!(approval["condition"], json!(CONDITION));
    let expires_at = approval["expires_at"].as_str().expect("a time");
    assert_eq!(
        expires_at.len(),
        "2026-12-06T10:00:00Z".len(),
        "{expires_at}"
    );
    assert!(expires_at.ends_with('Z'), "{expires_at}");

    assert_eq!(pets(&s), pets_before, "the pet is not sold");
    assert_eq!(side_effects(&s), effects_before, "nothing ran");
    let kept = requests(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].id, approval["id"].as_str().unwrap());
    assert_eq!(kept[0].tool, "sell_pet_tool");
    assert_eq!(kept[0].arguments, json!({ "id": 2, "price": 420 }));
    assert_eq!(
        (
            kept[0].requester_role.as_str(),
            kept[0].requester_subject.as_str()
        ),
        ("clerk", "alice")
    );
    assert_eq!(kept[0].tenant, "");
    assert_eq!(kept[0].status, "pending");
    // Seven days, and the time the agent is told is the time kept.
    let (days, told): (bool, String) = database(&s)
        .query_one(
            "SELECT expires_at - created_at = interval '7 days', \
                    to_char(expires_at at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') \
               FROM donat.approval_request",
            &[],
        )
        .map(|row| (row.get(0), row.get(1)))
        .expect("read the expiry");
    assert!(days);
    assert_eq!(told, expires_at);

    // Exactly 400.00 is "400 dollars or more".
    waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 1, "price": 400.00 }),
    ));
    assert_eq!(pets(&s), pets_before);
}

#[test]
fn every_call_of_a_table_tool_without_a_condition_waits() {
    let s = served("mcp_supervision_table_waits");
    let before = pets(&s);
    let approval = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } }),
    ));
    assert_eq!(approval["by"], json!(["manager"]));
    assert_eq!(approval["condition"], Json::Null);
    assert_eq!(pets(&s), before);
    assert_eq!(
        requests(&s)[0].arguments,
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } })
    );
}

#[test]
fn a_request_keeps_the_session_that_asked_and_no_role_selector() {
    // S1: the role is kept as the one the session acts in; the person and
    // every other variable as the session said them; nothing that selects a
    // role is kept.
    let s = served("mcp_supervision_session");
    waiting(&call_tool_with(
        &s,
        &[
            ("X-Donat-Role", "clerk"),
            ("X-Hasura-Role", "clerk"),
            ("X-Donat-Allowed-Roles", "{clerk,manager}"),
            ("X-Hasura-Allowed-Roles", "{clerk,manager}"),
            ("X-Donat-Default-Role", "clerk"),
            ("X-Hasura-Default-Role", "clerk"),
            ("X-Donat-User-Id", "alice"),
            ("X-Donat-Desk", "front"),
        ],
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    let kept = requests(&s);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].requester_role, "clerk");
    assert_eq!(kept[0].requester_subject, "alice");
    assert_eq!(
        kept[0].session,
        json!({ "x-donat-user-id": "alice", "x-donat-desk": "front" })
    );
}

#[test]
fn a_request_without_a_subject_is_refused_and_writes_nothing() {
    let s = served("mcp_supervision_nobody");
    let before = pets(&s);
    let refused = call_tool_with(
        &s,
        &[("X-Donat-Role", "clerk")],
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    );
    assert_eq!(
        refusal(&refused),
        "this call needs approval, and a request for approval belongs to a person: the request carries no x-donat-user-id. Nothing was done."
    );
    assert_eq!(pets(&s), before);
    assert_eq!(requests(&s), vec![]);
}

#[test]
fn a_call_the_planner_refuses_is_refused_and_not_kept() {
    // The approver must never be asked about a call that could not run: a
    // call the planner refuses is refused exactly as it always was.
    let s = served("mcp_supervision_unplannable");
    let refused = call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "price": 420 }),
    );
    assert_eq!(refusal(&refused), "graphql error");
    assert!(
        refused["structuredContent"]["errors"][0]["message"].is_string(),
        "the planner's own errors: {refused}"
    );
    // clerk may not set a pet's owner: refused by the table tool's own check,
    // before anything is asked of anyone.
    let refused = call_tool(
        &s,
        "clerk",
        "alice",
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "owner": "bob" } }),
    );
    assert_eq!(refusal(&refused), "'set' contains non-writable column");
    assert_eq!(requests(&s), vec![]);
}

#[test]
fn a_condition_that_cannot_read_its_argument_refuses_the_call() {
    // S11: a price sent as a string is not a decimal. The call is neither
    // kept nor made — never let through as if no approval were needed.
    let s = served("mcp_supervision_unreadable");
    let before = pets(&s);
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "sell_pet_tool",
            json!({ "id": 2, "price": "420.00" }),
        )),
        "argument `price` cannot be read by approval rule `sale_needs_a_manager`: it must be decimal. Nothing was done."
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "sell_pet_tool",
            json!({ "id": 2 }),
        )),
        "argument `price` is required by approval rule `sale_needs_a_manager`. Nothing was done."
    );
    assert_eq!(pets(&s), before);
    assert_eq!(requests(&s), vec![]);
}

#[test]
fn the_same_call_twice_is_one_request() {
    let s = served("mcp_supervision_twice");
    let first = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    // The same arguments in another order are the same call.
    let again = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "price": 420, "id": 2 }),
    ));
    assert_eq!(again, first);
    // Another person's same call, and the same person's other call, are
    // requests of their own.
    let bob = waiting(&call_tool(
        &s,
        "clerk",
        "bob",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    assert_ne!(bob["id"], first["id"]);
    let other = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 450 }),
    ));
    assert_ne!(other["id"], first["id"]);
    assert_eq!(requests(&s).len(), 3);

    // A request that lapsed no longer waits: the same call is a new one.
    database(&s)
        .execute(
            "UPDATE donat.approval_request SET created_at = now() - interval '8 days', \
                    expires_at = now() - interval '1 day' WHERE id = $1::text::uuid",
            &[&first["id"].as_str().unwrap()],
        )
        .expect("backdate the first request");
    let renewed = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    assert_ne!(renewed["id"], first["id"]);
    let statuses: Vec<(String, String)> = requests(&s)
        .into_iter()
        .map(|request| (request.id, request.status))
        .collect();
    assert!(statuses.contains(&(
        first["id"].as_str().unwrap().to_string(),
        "expired".to_string()
    )));
    assert!(statuses.contains(&(
        renewed["id"].as_str().unwrap().to_string(),
        "pending".to_string()
    )));
}

#[test]
fn two_concurrent_first_requests_make_one() {
    // S19 under concurrency: eight first requests of one call at once are one
    // request, and every caller is told its id.
    let s = served("mcp_supervision_concurrent_requests");
    let results = call_concurrently(
        &s,
        8,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    );
    let ids: std::collections::BTreeSet<String> = results
        .iter()
        .map(|result| waiting(result)["id"].as_str().expect("an id").to_string())
        .collect();
    assert_eq!(ids.len(), 1, "{results:#?}");
    let kept = requests(&s);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(Some(&kept[0].id), ids.iter().next());
}

#[test]
fn tools_list_says_which_calls_wait() {
    let s = served("mcp_supervision_tools_list");
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        &as_person("clerk", "alice"),
    );
    assert_eq!(status, 200, "{response}");
    let description = |name: &str| {
        response["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is listed: {response}"))["description"]
            .clone()
    };
    assert_eq!(
        description("sell_pet_tool"),
        json!(
            "Sell one pet at a price. A call waits for approval by manager when the pet is sold at 400 dollars or more; it then returns a request id instead of a result."
        )
    );
    assert_eq!(
        description("pets_update"),
        json!(
            "Change pets. Every call waits for approval by manager; it returns a request id instead of a result."
        )
    );
    // Every other tool is described exactly as the deployment wrote it.
    assert_eq!(description("pets_insert"), json!("Add a pet."));
    assert_eq!(
        description("sell_pet_command"),
        json!("Sell one pet by command.")
    );
}

#[test]
fn a_decimal_argument_is_compared_with_a_numeric_column_in_a_guard() {
    // Spec 014 §3.5 left unverified that a command's `decimal!` argument binds
    // to a `decimal!` rule parameter beside a `numeric(10,2)` step column. It
    // does: Bella, listed at 420.00, sells at 420 and at 420.00, and a sale at
    // any other price is refused by the guard and changes nothing.
    let s = served("mcp_supervision_decimal_guard");
    let sell = |pet: i32, price: &str| {
        let (status, response) = s.post(
            "/v1/graphql",
            &json!({ "query": format!(
                "mutation {{ mark_pet_sold(pet_id: {pet}, price: {price}) {{ pet_id status }} }}"
            ) }),
            &as_person("clerk", "alice"),
        );
        assert_eq!(status, 200, "{response}");
        response
    };
    let refused = sell(2, "419.99");
    assert!(refused.get("errors").is_some(), "{refused}");
    assert_eq!(pets(&s)[1].3, "available");
    let sold = sell(2, "420.00");
    assert_eq!(
        sold["data"]["mark_pet_sold"],
        json!({ "pet_id": 2, "status": "sold" }),
        "{sold}"
    );
    let sold = sell(1, "350");
    assert_eq!(
        sold["data"]["mark_pet_sold"],
        json!({ "pet_id": 1, "status": "sold" }),
        "{sold}"
    );
}

// ------------------------------------------------------------ list_my_calls

/// `list_my_calls` as `role`/`subject` with `arguments`: the JSON-RPC result.
#[track_caller]
fn my_calls(s: &donat_conformance::Running, role: &str, subject: &str, arguments: Json) -> Json {
    call_tool(s, role, subject, "list_my_calls", arguments)
}

/// The calls a `list_my_calls` that succeeded lists.
#[track_caller]
fn listed(result: &Json) -> Vec<Json> {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"]["calls"]
        .as_array()
        .unwrap_or_else(|| panic!("a list of calls: {result}"))
        .clone()
}

#[test]
fn list_my_calls_is_the_callers_own() {
    // S20: a person sees the calls they asked at this desk, newest first, and
    // nobody else's.
    let s = served("mcp_supervision_my_calls");
    let first = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    let second = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } }),
    ));
    let bobs = waiting(&call_tool(
        &s,
        "clerk",
        "bob",
        "sell_pet_tool",
        json!({ "id": 3, "price": 500 }),
    ));

    let mine = listed(&my_calls(&s, "clerk", "alice", json!({})));
    assert_eq!(mine.len(), 2, "{mine:#?}");
    assert_eq!(mine[0]["id"], second["id"], "newest first");
    assert_eq!(mine[1]["id"], first["id"]);
    let call = &mine[1];
    assert_eq!(call["tool"], json!("sell_pet_tool"));
    assert_eq!(call["arguments"], json!({ "id": 2, "price": 420 }));
    assert_eq!(call["status"], json!("pending"));
    assert_eq!(call["expires_at"], first["expires_at"]);
    let requested_at = call["requested_at"].as_str().expect("a time");
    assert!(
        requested_at.ends_with('Z') && requested_at.len() == 20,
        "{requested_at}"
    );
    for empty in ["decided_at", "decided_by", "rejection", "result", "error"] {
        assert_eq!(call[empty], Json::Null, "{empty}: {call}");
    }
    assert!(call.get("result_omitted").is_none(), "{call}");
    let mut keys = call.as_object().expect("a call").keys().collect::<Vec<_>>();
    keys.sort();
    assert_eq!(
        keys,
        [
            "arguments",
            "decided_at",
            "decided_by",
            "error",
            "expires_at",
            "id",
            "rejection",
            "requested_at",
            "result",
            "status",
            "tool"
        ]
    );

    // Bob sees his; alice's are not his.
    let his = listed(&my_calls(&s, "clerk", "bob", json!({})));
    assert_eq!(his.len(), 1);
    assert_eq!(his[0]["id"], bobs["id"]);
    // One call by id, and an id that is somebody else's is no call of hers.
    let one = listed(&my_calls(
        &s,
        "clerk",
        "alice",
        json!({ "id": first["id"] }),
    ));
    assert_eq!(one.len(), 1);
    assert_eq!(one[0]["id"], first["id"]);
    assert_eq!(
        listed(&my_calls(&s, "clerk", "alice", json!({ "id": bobs["id"] }))),
        Vec::<Json>::new()
    );
    // By status, and at most `limit`.
    assert_eq!(
        listed(&my_calls(
            &s,
            "clerk",
            "alice",
            json!({ "status": "pending", "limit": 1 })
        ))
        .len(),
        1
    );
    assert_eq!(
        listed(&my_calls(
            &s,
            "clerk",
            "alice",
            json!({ "status": "executed" })
        )),
        Vec::<Json>::new()
    );
}

#[test]
fn list_my_calls_shows_a_lapsed_request_as_expired() {
    // A request past its expiry is expired whether or not anything swept it.
    let s = served("mcp_supervision_my_lapsed");
    let request = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    database(&s)
        .execute(
            "UPDATE donat.approval_request SET created_at = now() - interval '8 days', \
                    expires_at = now() - interval '1 day'",
            &[],
        )
        .expect("backdate the request");
    let mine = listed(&my_calls(&s, "clerk", "alice", json!({})));
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0]["id"], request["id"]);
    assert_eq!(mine[0]["status"], json!("expired"));
    assert_eq!(
        listed(&my_calls(
            &s,
            "clerk",
            "alice",
            json!({ "status": "expired" })
        ))
        .len(),
        1
    );
    assert_eq!(
        listed(&my_calls(
            &s,
            "clerk",
            "alice",
            json!({ "status": "pending" })
        )),
        Vec::<Json>::new()
    );
    assert_eq!(requests(&s)[0].status, "pending", "nothing was written");
}

#[test]
fn list_my_calls_refusals_say_why() {
    let s = served("mcp_supervision_my_refusals");
    let message = |role: &str, arguments: Json| refusal(&my_calls(&s, role, "alice", arguments));
    // Neither the auditor nor the manager is published a supervised tool.
    assert_eq!(
        message("auditor", json!({})),
        "tool is not available for this role"
    );
    assert_eq!(
        message("manager", json!({})),
        "tool is not available for this role"
    );
    assert_eq!(
        message("clerk", json!({ "who": "bob" })),
        "unknown argument"
    );
    assert_eq!(
        message("clerk", json!({ "id": "seven" })),
        "id must be a UUID"
    );
    assert_eq!(message("clerk", json!({ "id": 7 })), "id must be a UUID");
    assert_eq!(
        message("clerk", json!({ "status": "done" })),
        "status must be one of pending, dispatched, executed, rejected, failed, expired"
    );
    for limit in [json!(0), json!(201), json!(1.5), json!("10")] {
        assert_eq!(
            message("clerk", json!({ "limit": limit })),
            "limit must be an integer from 1 to 200"
        );
    }
    assert_eq!(
        refusal(&call_tool_with(
            &s,
            &[("X-Donat-Role", "clerk")],
            "list_my_calls",
            json!({})
        )),
        "list_my_calls needs to know who is asking: the request carries no x-donat-user-id"
    );
}

#[test]
fn tools_list_lists_list_my_calls_to_who_may_ask() {
    let s = served("mcp_supervision_my_calls_listed");
    let names = |role: &str| {
        let (status, response) = s.post(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
            &as_person(role, "someone"),
        );
        assert_eq!(status, 200, "{response}");
        response["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|tool| tool["name"].as_str().expect("a name").to_string())
            .collect::<Vec<_>>()
    };
    let clerk = names("clerk");
    assert_eq!(
        &clerk[..3],
        ["preview_call", "list_my_calls", "sell_pet_tool"]
    );
    assert!(!names("auditor").contains(&"list_my_calls".to_string()));
}

// ---------------------------------------------- list_pending_calls, reject_call

/// `list_pending_calls` as `role`/`subject`: the calls it lists.
#[track_caller]
fn pending_for(s: &donat_conformance::Running, role: &str, subject: &str) -> Vec<Json> {
    listed(&call_tool(
        s,
        role,
        subject,
        "list_pending_calls",
        json!({}),
    ))
}

/// The ids of the calls `list_pending_calls` lists to `role`/`subject`.
#[track_caller]
fn pending_ids(s: &donat_conformance::Running, role: &str, subject: &str) -> Vec<String> {
    pending_for(s, role, subject)
        .iter()
        .map(|call| call["id"].as_str().expect("an id").to_string())
        .collect()
}

/// `reject_call` of `id` with `reason` as `role`/`subject`.
#[track_caller]
fn reject(
    s: &donat_conformance::Running,
    role: &str,
    subject: &str,
    id: &Json,
    reason: &str,
) -> Json {
    call_tool(
        s,
        role,
        subject,
        "reject_call",
        json!({ "id": id, "reason": reason }),
    )
}

/// The one sentence every id an approver may not decide is refused with.
fn not_waiting(id: &Json) -> String {
    format!(
        "no call `{}` is waiting for your approval",
        id.as_str().expect("an id")
    )
}

/// Bella's sale at 420 and Rex's renaming, asked by alice the clerk: the
/// `approval` of each.
fn two_requests(s: &donat_conformance::Running) -> (Json, Json) {
    let sale = waiting(&call_tool(
        s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    let renaming = waiting(&call_tool(
        s,
        "clerk",
        "alice",
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } }),
    ));
    (sale, renaming)
}

#[test]
fn list_pending_calls_lists_what_waits_for_the_approver() {
    let s = served("mcp_supervision_pending");
    let (sale, renaming) = two_requests(&s);
    let calls = pending_for(&s, "manager", "carol");
    assert_eq!(calls.len(), 2, "{calls:#?}");
    // Oldest first, with who asked, why it waits and until when.
    assert_eq!(calls[0]["id"], sale["id"]);
    assert_eq!(calls[0]["tool"], json!("sell_pet_tool"));
    assert_eq!(calls[0]["arguments"], json!({ "id": 2, "price": 420 }));
    assert_eq!(
        calls[0]["requested_by"],
        json!({ "role": "clerk", "subject": "alice" })
    );
    assert_eq!(calls[0]["expires_at"], sale["expires_at"]);
    assert_eq!(calls[0]["condition"], json!(CONDITION));
    let requested_at = calls[0]["requested_at"].as_str().expect("a time");
    assert!(
        requested_at.ends_with('Z') && requested_at.len() == 20,
        "{requested_at}"
    );
    let mut keys = calls[0]
        .as_object()
        .expect("a call")
        .keys()
        .collect::<Vec<_>>();
    keys.sort();
    assert_eq!(
        keys,
        [
            "arguments",
            "condition",
            "expires_at",
            "id",
            "requested_at",
            "requested_by",
            "tool"
        ]
    );
    assert_eq!(calls[1]["id"], renaming["id"]);
    assert_eq!(calls[1]["condition"], Json::Null);
    let first = listed(&call_tool(
        &s,
        "manager",
        "carol",
        "list_pending_calls",
        json!({ "limit": 1 }),
    ));
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["id"], sale["id"]);

    // A request that lapsed is not listed, whether or not anything swept it.
    database(&s)
        .execute(
            "UPDATE donat.approval_request SET created_at = now() - interval '8 days', \
                    expires_at = now() - interval '1 day' WHERE id = $1::text::uuid",
            &[&sale["id"].as_str().unwrap()],
        )
        .expect("backdate the sale");
    assert_eq!(
        pending_ids(&s, "manager", "carol"),
        [renaming["id"].as_str().unwrap()]
    );
}

#[test]
fn a_waiting_call_that_no_longer_proves_is_not_listed() {
    // A redeploy made the saved mutation require an argument the waiting sale
    // was not asked with: it could not run as it was asked, and the manager
    // is not asked about it. Nothing is deleted: a redeploy back lists it
    // again.
    let mut s = served("mcp_supervision_pending_proof");
    let (sale, renaming) = two_requests(&s);
    let mut original = String::new();
    s.restart_with(|metadata| {
        let query = &mut metadata.query_collections[0].definition.queries[0];
        assert_eq!(query.name, "SellPet");
        original = query.query.clone();
        query.query = "mutation ($id: Int!, $price: numeric!, $note: String!) { update_pet_by_pk(pk_columns: {id: $id}, _set: {status: $note, price: $price}) { id } }".to_string();
    });
    assert_eq!(
        pending_ids(&s, "manager", "carol"),
        [renaming["id"].as_str().unwrap()]
    );
    assert_eq!(requests(&s).len(), 2, "nothing was deleted");
    s.restart_with(|metadata| {
        metadata.query_collections[0].definition.queries[0].query = original;
    });
    assert_eq!(
        pending_ids(&s, "manager", "carol"),
        [
            sale["id"].as_str().unwrap(),
            renaming["id"].as_str().unwrap()
        ]
    );
}

#[test]
fn a_rejected_call_is_not_made_and_its_reason_reaches_the_requester() {
    let s = served("mcp_supervision_reject");
    let before = pets(&s);
    let (sale, _) = two_requests(&s);
    let rejected = reject(
        &s,
        "manager",
        "carol",
        &sale["id"],
        "  Bella is reserved for a show.  ",
    );
    assert_eq!(rejected["isError"], json!(false), "{rejected}");
    assert_eq!(
        rejected["structuredContent"],
        json!({ "id": sale["id"], "status": "rejected" })
    );
    assert_eq!(pets(&s), before, "nothing was made");
    // The person who asked is told who decided and why.
    let mine = listed(&my_calls(&s, "clerk", "alice", json!({ "id": sale["id"] })));
    assert_eq!(mine[0]["status"], json!("rejected"));
    assert_eq!(mine[0]["rejection"], json!("Bella is reserved for a show."));
    assert_eq!(
        mine[0]["decided_by"],
        json!({ "role": "manager", "subject": "carol" })
    );
    assert!(mine[0]["decided_at"].is_string(), "{mine:?}");
    assert_eq!(mine[0]["result"], Json::Null);
    // A call is decided once, and is no longer listed to anyone.
    assert!(
        !pending_ids(&s, "manager", "carol").contains(&sale["id"].as_str().unwrap().to_string())
    );
    assert_eq!(
        refusal(&reject(&s, "manager", "dave", &sale["id"], "again")),
        not_waiting(&sale["id"])
    );
}

#[test]
fn the_person_who_asked_cannot_approve_at_another_role() {
    // S2: alice asked as a clerk; her token may also grant her the manager's
    // desk. She is not shown her own call there, and cannot decide it.
    let s = served("mcp_supervision_own_call");
    let (sale, _) = two_requests(&s);
    assert_eq!(pending_ids(&s, "manager", "alice"), Vec::<String>::new());
    assert_eq!(
        refusal(&reject(&s, "manager", "alice", &sale["id"], "mine")),
        not_waiting(&sale["id"])
    );
    assert_eq!(requests(&s)[0].status, "pending");
}

/// The served `mcp.yaml` with the sale published to the manager too, and
/// decided by a clerk or a manager: a desk that both asks and decides.
fn both_desks_mcp() -> String {
    let mcp = served_mcp().replace(
        "    permissions: [clerk]\n    arguments: { id: The pet's number., price: The price it is sold at. }\n    approval:\n      by: [manager]\n",
        "    permissions: [clerk, manager]\n    arguments: { id: The pet's number., price: The price it is sold at. }\n    approval:\n      by: [manager, clerk]\n",
    );
    assert_ne!(mcp, served_mcp());
    mcp
}

#[test]
fn a_call_asked_at_a_role_is_not_decided_at_that_role() {
    // S3: a manager's call is decided by a clerk, a clerk's by a manager —
    // never at the desk it was asked at, whoever sits there.
    let s = served_with("mcp_supervision_two_desks", both_desks_mcp());
    let by_manager = waiting(&call_tool(
        &s,
        "manager",
        "dave",
        "sell_pet_tool",
        json!({ "id": 3, "price": 500 }),
    ));
    let by_clerk = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    assert_eq!(by_manager["by"], json!(["manager", "clerk"]));
    assert_eq!(
        pending_ids(&s, "manager", "carol"),
        [by_clerk["id"].as_str().unwrap()]
    );
    assert_eq!(
        pending_ids(&s, "clerk", "bob"),
        [by_manager["id"].as_str().unwrap()]
    );
    assert_eq!(
        refusal(&reject(&s, "manager", "carol", &by_manager["id"], "no")),
        not_waiting(&by_manager["id"])
    );
    assert_eq!(
        refusal(&reject(&s, "clerk", "bob", &by_clerk["id"], "no")),
        not_waiting(&by_clerk["id"])
    );
    let statuses: Vec<String> = requests(&s)
        .into_iter()
        .map(|request| request.status)
        .collect();
    assert_eq!(statuses, ["pending", "pending"]);
}

#[test]
fn every_id_the_approver_may_not_decide_is_refused_alike() {
    // S5: an unknown id, a decided one, an expired one and the approver's own
    // are refused in one sentence, byte for byte but for the id itself.
    let s = served("mcp_supervision_alike");
    let (sale, renaming) = two_requests(&s);
    let own = waiting(&call_tool(
        &s,
        "clerk",
        "carol",
        "sell_pet_tool",
        json!({ "id": 3, "price": 500 }),
    ));
    assert_eq!(
        reject(&s, "manager", "carol", &renaming["id"], "no")["isError"],
        json!(false)
    );
    database(&s)
        .execute(
            "UPDATE donat.approval_request SET created_at = now() - interval '8 days', \
                    expires_at = now() - interval '1 day' WHERE id = $1::text::uuid",
            &[&sale["id"].as_str().unwrap()],
        )
        .expect("backdate the sale");
    let unknown = json!("4f1c2a8e-0000-4000-8000-000000000000");
    for id in [&unknown, &renaming["id"], &sale["id"], &own["id"]] {
        let message = refusal(&reject(&s, "manager", "carol", id, "no"));
        assert_eq!(
            message.replace(id.as_str().unwrap(), "<id>"),
            "no call `<id>` is waiting for your approval"
        );
    }
}

#[test]
fn reject_call_refusals_say_why() {
    let s = served("mcp_supervision_reject_refusals");
    let (sale, _) = two_requests(&s);
    let message = |role: &str, arguments: Json| {
        refusal(&call_tool(&s, role, "carol", "reject_call", arguments))
    };
    let id = sale["id"].clone();
    // Only a role some approval admits decides.
    assert_eq!(
        message("clerk", json!({ "id": id, "reason": "no" })),
        "tool is not available for this role"
    );
    assert_eq!(
        message("auditor", json!({ "id": id, "reason": "no" })),
        "tool is not available for this role"
    );
    assert_eq!(
        message(
            "manager",
            json!({ "id": id, "reason": "no", "role": "clerk" })
        ),
        "unknown argument"
    );
    assert_eq!(
        message("manager", json!({ "reason": "no" })),
        "id must be a UUID"
    );
    assert_eq!(
        message("manager", json!({ "id": "seven", "reason": "no" })),
        "id must be a UUID"
    );
    assert_eq!(
        message("manager", json!({ "id": id })),
        "reason must not be empty"
    );
    assert_eq!(
        message("manager", json!({ "id": id, "reason": "   " })),
        "reason must not be empty"
    );
    assert_eq!(
        message("manager", json!({ "id": id, "reason": "one\ntwo" })),
        "reason must be one line of at most 512 bytes"
    );
    assert_eq!(
        message("manager", json!({ "id": id, "reason": "x".repeat(513) })),
        "reason must be one line of at most 512 bytes"
    );
    assert_eq!(
        message("manager", json!({ "id": id, "reason": "fine\u{200b}" })),
        "reason holds a character a reader cannot see (U+200B)"
    );
    assert_eq!(
        refusal(&call_tool_with(
            &s,
            &[("X-Donat-Role", "manager")],
            "reject_call",
            json!({ "id": id, "reason": "no" })
        )),
        "reject_call needs to know who is deciding: the request carries no x-donat-user-id"
    );
    assert_eq!(
        refusal(&call_tool_with(
            &s,
            &[("X-Donat-Role", "manager")],
            "list_pending_calls",
            json!({})
        )),
        "list_pending_calls needs to know who is deciding: the request carries no x-donat-user-id"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "clerk",
            "alice",
            "list_pending_calls",
            json!({})
        )),
        "tool is not available for this role"
    );
    assert_eq!(
        refusal(&call_tool(
            &s,
            "manager",
            "carol",
            "list_pending_calls",
            json!({ "limit": 0 })
        )),
        "limit must be an integer from 1 to 200"
    );
    assert_eq!(requests(&s)[0].status, "pending", "nothing was decided");
}

// ------------------------------------------------------------ a tenanted stand

/// Two shops, both served, each with one pet; a clerk renames a pet through a
/// table tool every call of which waits for a manager of the same shop.
const TENANTED_TABLES: &str = "
CREATE TABLE shop (id TEXT PRIMARY KEY, status TEXT NOT NULL);
INSERT INTO shop VALUES ('alpha', 'active'), ('beta', 'active');
CREATE TABLE pet (
  id INT PRIMARY KEY,
  tenant_id TEXT NOT NULL REFERENCES shop (id),
  name TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'available'
);
INSERT INTO pet (id, tenant_id, name) VALUES (1, 'alpha', 'Rex'), (2, 'beta', 'Bella');
";

const TENANTED_DATABASES: &str = "\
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
      update_permissions:
        - role: clerk
          permission: { columns: [name, status], filter: {}, check: {} }
        - role: manager
          permission: { columns: [name, status], filter: {}, check: {} }
    - table: { schema: public, name: shop }
";

const TENANCY: &str = "\
source: default
variable: X-Donat-Tenant-Id
key: tenant_id
registry:
  table: { schema: public, name: shop }
  key: id
  status: { column: status, serving: [active] }
keys:
  - table: { schema: public, name: shop }
    key: id
";

const TENANTED_MCP: &str = "\
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - operation: update
        name: pets_update
        description: Change pets.
        permissions: [clerk]
        approval:
          by: [manager]
";

/// The tenanted stand, started.
fn tenanted(suite: &str) -> donat_conformance::Running {
    let dir = std::env::temp_dir().join(format!(
        "dist_mcp_supervision_tenanted_{}_{suite}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for (rel, content) in [
        ("version.yaml", "version: 3\n"),
        ("databases/databases.yaml", TENANTED_DATABASES),
        ("tenancy.yaml", TENANCY),
        ("mcp.yaml", TENANTED_MCP),
    ] {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().expect("a directory")).expect("create the directory");
        std::fs::write(path, content).expect("write a metadata file");
    }
    let metadata = donat_metadata::load_metadata_dir(&dir).expect("the tenanted deployment loads");
    let s = donat_conformance::Suite::new(suite)
        .initial_metadata(metadata)
        .with_migrations()
        .start();
    database(&s)
        .batch_execute(TENANTED_TABLES)
        .expect("create and seed the tenanted tables");
    s
}

/// A request as `role` of `tenant`, made by `subject`.
fn in_shop(role: &str, subject: &str, tenant: &str) -> [(&'static str, String); 3] {
    [
        ("X-Donat-Role", role.to_string()),
        ("X-Donat-User-Id", subject.to_string()),
        ("X-Donat-Tenant-Id", tenant.to_string()),
    ]
}

#[track_caller]
fn call_in_shop(
    s: &donat_conformance::Running,
    who: [(&'static str, String); 3],
    name: &str,
    arguments: Json,
) -> Json {
    let headers: Vec<(&str, &str)> = who
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    call_tool_with(s, &headers, name, arguments)
}

/// Alpha's clerk alice asks to rename Rex: the `approval`.
fn alpha_request(s: &donat_conformance::Running) -> Json {
    waiting(&call_in_shop(
        s,
        in_shop("clerk", "alice", "alpha"),
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rexy" } }),
    ))
}

#[test]
fn another_tenants_approver_sees_nothing_and_is_told_nothing() {
    // S4: a request is kept in the tenant it was asked in. Another shop's
    // manager is not shown it and is refused it in the sentence an unknown id
    // gets.
    let s = tenanted("mcp_supervision_tenants");
    let request = alpha_request(&s);
    let kept = requests(&s);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].tenant, "alpha");
    assert_eq!(kept[0].session["x-donat-tenant-id"], json!("alpha"));

    let beta = listed(&call_in_shop(
        &s,
        in_shop("manager", "carol", "beta"),
        "list_pending_calls",
        json!({}),
    ));
    assert_eq!(beta, Vec::<Json>::new());
    assert_eq!(
        refusal(&call_in_shop(
            &s,
            in_shop("manager", "carol", "beta"),
            "reject_call",
            json!({ "id": request["id"], "reason": "not yours" })
        )),
        not_waiting(&request["id"])
    );
    assert_eq!(requests(&s)[0].status, "pending");

    // The same person in the shop the request was asked in decides it.
    let alpha = listed(&call_in_shop(
        &s,
        in_shop("manager", "carol", "alpha"),
        "list_pending_calls",
        json!({}),
    ));
    assert_eq!(alpha.len(), 1);
    assert_eq!(alpha[0]["id"], request["id"]);
    // A request without a tenant is refused in the planner's sentence.
    assert_eq!(
        refusal(&call_tool(
            &s,
            "manager",
            "carol",
            "list_pending_calls",
            json!({})
        )),
        "this deployment is tenanted and the request carries no x-donat-tenant-id. A tenant is read from a verified token and from nothing else."
    );
}

// -------------------------------------------------------------- approve_call

/// `approve_call` of `id` as `role`/`subject`.
#[track_caller]
fn approve(s: &donat_conformance::Running, role: &str, subject: &str, id: &Json) -> Json {
    call_tool(s, role, subject, "approve_call", json!({ "id": id }))
}

/// How many audit rows a pet has: one per change the database made to it.
fn audits(s: &donat_conformance::Running, pet: i32) -> i64 {
    database(s)
        .query_one("SELECT count(*) FROM audit WHERE pet_id = $1", &[&pet])
        .expect("count the audit rows")
        .get(0)
}

/// The same tool call made at once by each `(role, subject, name, arguments)`,
/// each on its own connection: the JSON-RPC result of each, in order.
fn calls_at_once(
    s: &donat_conformance::Running,
    calls: Vec<(&str, String, &str, Json)>,
) -> Vec<Json> {
    let url = format!("{}/mcp", s.base_url());
    let barrier = std::sync::Barrier::new(calls.len());
    std::thread::scope(|scope| {
        let handles: Vec<_> = calls
            .into_iter()
            .map(|(role, subject, name, arguments)| {
                let (url, barrier) = (&url, &barrier);
                scope.spawn(move || {
                    let client = reqwest::blocking::Client::builder()
                        .timeout(std::time::Duration::from_secs(60))
                        .build()
                        .expect("an HTTP client");
                    let request = client
                        .post(url)
                        .header("Accept", "application/json, text/event-stream")
                        .header("MCP-Protocol-Version", "2025-06-18")
                        .header("X-Donat-Role", role)
                        .header("X-Donat-User-Id", subject.as_str())
                        .json(&json!({
                            "jsonrpc": "2.0",
                            "id": 1,
                            "method": "tools/call",
                            "params": { "name": name, "arguments": arguments }
                        }));
                    barrier.wait();
                    let response: Json = request
                        .send()
                        .expect("a tools/call request")
                        .json()
                        .expect("a JSON-RPC response");
                    response["result"].clone()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("a caller thread"))
            .collect()
    })
}

/// The decider of request `id`, as `(status, decider_role, decider_subject)`.
fn decision(s: &donat_conformance::Running, id: &Json) -> (String, Option<String>, Option<String>) {
    database(s)
        .query_one(
            "SELECT status, decider_role, decider_subject FROM donat.approval_request \
              WHERE id = $1::text::uuid",
            &[&id.as_str().expect("an id")],
        )
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .expect("read the decision")
}

#[test]
fn an_approved_call_runs_as_the_requester() {
    // The manager approves Bella's sale; it is made, once, as alice asked it.
    // The manager is not handed what it returned — it was read under alice's
    // permissions — and alice is.
    let s = served("mcp_supervision_approve");
    let (sale, renaming) = two_requests(&s);
    let audited = audits(&s, 2);
    let approved = approve(&s, "manager", "carol", &sale["id"]);
    assert_eq!(approved["isError"], json!(false), "{approved}");
    assert_eq!(
        approved["structuredContent"],
        json!({ "id": sale["id"], "status": "executed" })
    );
    let after = pets(&s);
    assert_eq!(
        (after[1].2.as_str(), after[1].3.as_str()),
        ("420.00", "sold")
    );
    assert_eq!(audits(&s, 2), audited + 1, "made once");
    assert_eq!(
        decision(&s, &sale["id"]),
        (
            "executed".to_string(),
            Some("manager".to_string()),
            Some("carol".to_string())
        )
    );
    let mine = listed(&my_calls(&s, "clerk", "alice", json!({ "id": sale["id"] })));
    assert_eq!(mine[0]["status"], json!("executed"));
    assert_eq!(
        mine[0]["result"]["update_pet_by_pk"]["status"],
        json!("sold"),
        "{mine:?}"
    );
    assert_eq!(
        mine[0]["decided_by"],
        json!({ "role": "manager", "subject": "carol" })
    );
    // A table tool's call is made as the table tool makes it.
    let approved = approve(&s, "manager", "carol", &renaming["id"]);
    assert_eq!(approved["isError"], json!(false), "{approved}");
    assert_eq!(pets(&s)[0].1, "Rexy");
    let mine = listed(&my_calls(
        &s,
        "clerk",
        "alice",
        json!({ "id": renaming["id"] }),
    ));
    assert_eq!(mine[0]["result"], json!({ "affected_rows": 1 }), "{mine:?}");
    // Decided once.
    assert_eq!(
        refusal(&approve(&s, "manager", "dave", &sale["id"])),
        not_waiting(&sale["id"])
    );
    assert_eq!(audits(&s, 2), audited + 1);
}

#[test]
fn an_approved_call_takes_the_requesters_session_variables() {
    // An insert presets the pet's owner from the person's id. Approved by
    // carol, the pet is alice's: the call ran with alice's session.
    let mcp = served_mcp().replace(
        "      - { operation: insert, name: pets_insert, description: Add a pet., permissions: [clerk] }\n",
        "      - operation: insert\n        name: pets_insert\n        description: Add a pet.\n        permissions: [clerk]\n        approval: { by: [manager] }\n",
    );
    assert_ne!(mcp, served_mcp());
    let databases = served_databases().replace(
        "      update_permissions:\n",
        "        - role: manager\n          permission:\n            columns: [id, name, price, status]\n            check: {}\n            set: { owner: x-donat-user-id }\n      update_permissions:\n",
    );
    assert_ne!(databases, served_databases());
    let s = served_variant("mcp_supervision_approve_preset", mcp, databases);
    let request = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "pets_insert",
        json!({ "objects": [{ "id": 4, "name": "Kit", "price": 80, "status": "available" }] }),
    ));
    assert_eq!(pets(&s).len(), 3, "nothing was inserted yet");
    let approved = approve(&s, "manager", "carol", &request["id"]);
    assert_eq!(approved["isError"], json!(false), "{approved}");
    assert_eq!(
        pets(&s)[3],
        (
            4,
            "Kit".to_string(),
            "80.00".to_string(),
            "available".to_string(),
            "alice".to_string()
        )
    );
}

#[test]
fn an_approved_call_runs_under_the_requesters_row_filter() {
    // S9: bob may change only his own pets. His request to sell alice's Bella
    // is approved by a manager who may change any pet — and changes nothing:
    // the call runs under bob's permissions, which an approval does not
    // widen.
    let s = served("mcp_supervision_approve_filter");
    let before = pets(&s);
    let request = waiting(&call_tool(
        &s,
        "clerk",
        "bob",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    let approved = approve(&s, "manager", "carol", &request["id"]);
    assert_eq!(approved["isError"], json!(false), "{approved}");
    assert_eq!(pets(&s), before, "bob's filter does not reach Bella");
    let his = listed(&my_calls(&s, "clerk", "bob", json!({})));
    assert_eq!(his[0]["status"], json!("executed"));
    assert_eq!(his[0]["result"], json!({ "update_pet_by_pk": null }));
}

#[test]
fn eight_concurrent_approvals_run_the_call_once() {
    // S6: eight managers approve one call at the same moment. One makes it;
    // seven are refused as for a call that is not waiting; the pet is changed
    // once, as its audit row count says.
    let s = served("mcp_supervision_eight_approvals");
    let (sale, _) = two_requests(&s);
    let audited = audits(&s, 2);
    let results = calls_at_once(
        &s,
        (0..8)
            .map(|n| {
                (
                    "manager",
                    format!("manager-{n}"),
                    "approve_call",
                    json!({ "id": sale["id"] }),
                )
            })
            .collect(),
    );
    let executed: Vec<usize> = results
        .iter()
        .enumerate()
        .filter(|(_, result)| result["isError"] == json!(false))
        .map(|(n, _)| n)
        .collect();
    assert_eq!(executed.len(), 1, "{results:#?}");
    for (n, result) in results.iter().enumerate() {
        if n == executed[0] {
            assert_eq!(
                result["structuredContent"],
                json!({ "id": sale["id"], "status": "executed" })
            );
        } else {
            assert_eq!(refusal(result), not_waiting(&sale["id"]), "{result}");
        }
    }
    assert_eq!(audits(&s, 2), audited + 1, "the pet was changed once");
    assert_eq!(
        decision(&s, &sale["id"]),
        (
            "executed".to_string(),
            Some("manager".to_string()),
            Some(format!("manager-{}", executed[0]))
        )
    );
}

#[test]
fn approve_then_reject_and_reject_then_approve_decide_once() {
    let s = served("mcp_supervision_decide_once");
    let (sale, renaming) = two_requests(&s);
    assert_eq!(
        approve(&s, "manager", "carol", &sale["id"])["isError"],
        json!(false)
    );
    assert_eq!(
        refusal(&reject(&s, "manager", "dave", &sale["id"], "too late")),
        not_waiting(&sale["id"])
    );
    assert_eq!(
        reject(&s, "manager", "carol", &renaming["id"], "no")["isError"],
        json!(false)
    );
    assert_eq!(
        refusal(&approve(&s, "manager", "dave", &renaming["id"])),
        not_waiting(&renaming["id"])
    );
    assert_eq!(pets(&s)[0].1, "Rex", "the rejected renaming was never made");

    // Four approvals and four rejections of one call at once: one decision.
    let request = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 1, "price": 500 }),
    ));
    let audited = audits(&s, 1);
    let results = calls_at_once(
        &s,
        (0..8)
            .map(|n| {
                if n % 2 == 0 {
                    (
                        "manager",
                        format!("manager-{n}"),
                        "approve_call",
                        json!({ "id": request["id"] }),
                    )
                } else {
                    (
                        "manager",
                        format!("manager-{n}"),
                        "reject_call",
                        json!({ "id": request["id"], "reason": "no" }),
                    )
                }
            })
            .collect(),
    );
    let decided = results
        .iter()
        .filter(|result| result["isError"] == json!(false))
        .count();
    assert_eq!(decided, 1, "{results:#?}");
    let (status, _, _) = decision(&s, &request["id"]);
    let expected_audits = if status == "executed" {
        audited + 1
    } else {
        audited
    };
    assert!(status == "executed" || status == "rejected", "{status}");
    assert_eq!(audits(&s, 1), expected_audits);
}

#[test]
fn an_approved_call_the_database_refuses_is_failed_and_wrote_nothing() {
    // S7: between the request and the approval the database came to refuse
    // the renaming. The approval runs it, it fails, nothing of it remains,
    // and the request is decided `failed` — a second approver does not retry
    // it. The person who asked is told why.
    let s = served("mcp_supervision_approve_failed");
    let (_, renaming) = two_requests(&s);
    database(&s)
        .batch_execute("ALTER TABLE pet ADD CONSTRAINT not_rexy CHECK (name <> 'Rexy')")
        .expect("refuse the renaming");
    let before = pets(&s);
    let audited = audits(&s, 1);
    let failed = approve(&s, "manager", "carol", &renaming["id"]);
    assert_eq!(
        refusal(&failed),
        format!(
            "call `{}` was approved and refused when it ran; the person who asked is told why, and it will not run again",
            renaming["id"].as_str().unwrap()
        )
    );
    assert_eq!(
        failed["structuredContent"],
        json!({ "id": renaming["id"], "status": "failed" })
    );
    assert_eq!(pets(&s), before);
    assert_eq!(audits(&s, 1), audited);
    assert_eq!(decision(&s, &renaming["id"]).0, "failed");
    let mine = listed(&my_calls(
        &s,
        "clerk",
        "alice",
        json!({ "id": renaming["id"] }),
    ));
    assert_eq!(mine[0]["status"], json!("failed"));
    assert_eq!(mine[0]["result"], Json::Null);
    assert_eq!(
        mine[0]["error"]["code"],
        json!("permission-error"),
        "{mine:?}"
    );
    assert_eq!(
        mine[0]["error"]["message"],
        json!("new row for relation \"pet\" violates check constraint \"not_rexy\"")
    );
    assert!(mine[0]["error"]["message"].is_string(), "{mine:?}");
    assert_eq!(
        refusal(&approve(&s, "manager", "dave", &renaming["id"])),
        not_waiting(&renaming["id"])
    );
}

#[test]
fn an_approved_call_after_a_redeploy_that_unpublished_it_does_not_run() {
    // S8: the sale was unpublished after it was asked. It is not listed, an
    // approval is refused as for a call that does not wait, and it stays as
    // it is: a redeploy back lists it, and it can be approved then.
    let mut s = served("mcp_supervision_unpublished");
    let (sale, _) = two_requests(&s);
    let mut published = None;
    s.restart_with(|metadata| {
        published = Some(metadata.mcp.clone());
        metadata
            .mcp
            .tools
            .retain(|tool| tool.name != "sell_pet_tool");
    });
    assert!(
        !pending_ids(&s, "manager", "carol").contains(&sale["id"].as_str().unwrap().to_string())
    );
    assert_eq!(
        refusal(&approve(&s, "manager", "carol", &sale["id"])),
        not_waiting(&sale["id"])
    );
    assert_eq!(decision(&s, &sale["id"]).0, "pending");
    assert_eq!(pets(&s)[1].3, "available");

    s.restart_with(|metadata| metadata.mcp = published.expect("the published tools"));
    assert!(
        pending_ids(&s, "manager", "carol").contains(&sale["id"].as_str().unwrap().to_string())
    );
    let approved = approve(&s, "manager", "carol", &sale["id"]);
    assert_eq!(approved["isError"], json!(false), "{approved}");
    assert_eq!(pets(&s)[1].3, "sold");
}

/// The deployment without its commands, and without the tool that runs one:
/// both commands set a pet's price, and a role a command runs as must be
/// able to.
fn without_commands(metadata: &mut donat_metadata::Metadata) {
    metadata.commands.clear();
    metadata
        .mcp
        .tools
        .retain(|tool| tool.name != "sell_pet_command");
}

/// `edit` applied to the update permission of `role` on `pet`.
fn edit_pet_update(
    metadata: &mut donat_metadata::Metadata,
    role: &str,
    edit: impl FnOnce(&mut donat_metadata::UpdatePermission),
) {
    let pet = metadata.sources[0]
        .tables
        .iter_mut()
        .find(|table| table.table.name() == "pet")
        .expect("pet is tracked");
    let entry = pet
        .update_permissions
        .iter_mut()
        .find(|entry| entry.role == role)
        .expect("the role may update pets");
    edit(&mut entry.permission);
}

#[test]
fn an_approved_call_after_the_requester_was_narrowed_does_not_run() {
    // A redeploy took the price out of what a clerk may set. The sale was
    // asked before; approved now, it is planned as the clerk who asked and
    // refused, and it stays waiting.
    let mut s = served("mcp_supervision_narrowed");
    let (sale, _) = two_requests(&s);
    s.restart_with(|metadata| {
        without_commands(metadata);
        edit_pet_update(metadata, "clerk", |permission| {
            permission.columns =
                serde_json::from_value(json!(["name", "status"])).expect("columns");
        });
    });
    let message = refusal(&approve(&s, "manager", "carol", &sale["id"]));
    let expected = format!(
        "call `{}` cannot run as role `clerk` any more: ",
        sale["id"].as_str().unwrap()
    );
    assert!(message.starts_with(&expected), "{message}");
    assert!(
        message.len() > expected.len(),
        "the planner says why: {message}"
    );
    assert_eq!(decision(&s, &sale["id"]).0, "pending");
    assert_eq!(pets(&s)[1].3, "available");
}

#[test]
fn an_approver_who_cannot_plan_the_call_is_refused() {
    // S10: a redeploy took the price out of what a manager may set. The
    // manager may still update pets — so the deployment starts — but could
    // not make this sale, and so may not approve it.
    let mut s = served("mcp_supervision_approver_narrowed");
    let (sale, _) = two_requests(&s);
    s.restart_with(|metadata| {
        without_commands(metadata);
        edit_pet_update(metadata, "manager", |permission| {
            permission.columns =
                serde_json::from_value(json!(["name", "status"])).expect("columns");
        });
    });
    let message = refusal(&approve(&s, "manager", "carol", &sale["id"]));
    let expected = format!(
        "you could not make call `{}` yourself, so you may not approve it: ",
        sale["id"].as_str().unwrap()
    );
    assert!(message.starts_with(&expected), "{message}");
    assert!(
        message.len() > expected.len(),
        "the planner says why: {message}"
    );
    assert_eq!(decision(&s, &sale["id"]).0, "pending");
    assert_eq!(pets(&s)[1].3, "available");
}

#[test]
fn an_approver_removed_from_by_is_told_the_call_does_not_exist() {
    // The sale was decided by a manager or an owner; a redeploy left only the
    // owner. The manager, still the approver of other calls, is told the sale
    // does not wait for them; the owner may approve it.
    let mcp = served_mcp().replace(
        "    approval:\n      by: [manager]\n      when:",
        "    approval:\n      by: [manager, owner]\n      when:",
    );
    assert_ne!(mcp, served_mcp());
    let databases = served_databases().replace(
        "        - role: manager\n          permission: { columns: [name, price, status], filter: {}, check: {} }\n",
        "        - role: manager\n          permission: { columns: [name, price, status], filter: {}, check: {} }\n        - role: owner\n          permission: { columns: [name, price, status], filter: {}, check: {} }\n",
    )
    .replace(
        "        - role: auditor\n          permission: { columns: '*', filter: {} }\n      insert_permissions:\n",
        "        - role: auditor\n          permission: { columns: '*', filter: {} }\n        - role: owner\n          permission: { columns: '*', filter: {} }\n      insert_permissions:\n",
    );
    assert_ne!(databases, served_databases());
    let mut s = served_variant("mcp_supervision_removed_approver", mcp, databases);
    let (sale, _) = two_requests(&s);
    s.restart_with(|metadata| {
        let tool = metadata
            .mcp
            .tools
            .iter_mut()
            .find(|tool| tool.name == "sell_pet_tool")
            .expect("the sale is published");
        tool.approval.as_mut().expect("supervised").by = vec!["owner".to_string()];
    });
    assert_eq!(
        refusal(&approve(&s, "manager", "carol", &sale["id"])),
        not_waiting(&sale["id"])
    );
    assert_eq!(decision(&s, &sale["id"]).0, "pending");
    let approved = approve(&s, "owner", "olga", &sale["id"]);
    assert_eq!(approved["isError"], json!(false), "{approved}");
    assert_eq!(pets(&s)[1].3, "sold");
}

#[test]
fn approve_call_is_refused_where_reject_call_is() {
    // The halves of S2, S3 and S5 that approve: the same sentence, and
    // nothing runs.
    let s = served("mcp_supervision_approve_alike");
    let (sale, renaming) = two_requests(&s);
    let before = pets(&s);
    // S2: alice at the manager's desk.
    assert_eq!(
        refusal(&approve(&s, "manager", "alice", &sale["id"])),
        not_waiting(&sale["id"])
    );
    // S5: unknown, decided, expired.
    let unknown = json!("4f1c2a8e-0000-4000-8000-000000000000");
    assert_eq!(
        refusal(&approve(&s, "manager", "carol", &unknown)),
        not_waiting(&unknown)
    );
    assert_eq!(
        reject(&s, "manager", "carol", &renaming["id"], "no")["isError"],
        json!(false)
    );
    assert_eq!(
        refusal(&approve(&s, "manager", "carol", &renaming["id"])),
        not_waiting(&renaming["id"])
    );
    database(&s)
        .execute(
            "UPDATE donat.approval_request SET created_at = now() - interval '8 days', \
                    expires_at = now() - interval '1 day' WHERE id = $1::text::uuid",
            &[&sale["id"].as_str().unwrap()],
        )
        .expect("backdate the sale");
    assert_eq!(
        refusal(&approve(&s, "manager", "carol", &sale["id"])),
        not_waiting(&sale["id"])
    );
    assert_eq!(pets(&s), before);
    // The argument checks.
    let message = |role: &str, arguments: Json| {
        refusal(&call_tool(&s, role, "carol", "approve_call", arguments))
    };
    assert_eq!(
        message("clerk", json!({ "id": sale["id"] })),
        "tool is not available for this role"
    );
    assert_eq!(message("manager", json!({})), "id must be a UUID");
    assert_eq!(
        message("manager", json!({ "id": "x" })),
        "id must be a UUID"
    );
    assert_eq!(
        message("manager", json!({ "id": sale["id"], "as": "alice" })),
        "unknown argument"
    );
    assert_eq!(
        refusal(&call_tool_with(
            &s,
            &[("X-Donat-Role", "manager")],
            "approve_call",
            json!({ "id": sale["id"] })
        )),
        "approve_call needs to know who is deciding: the request carries no x-donat-user-id"
    );
}

#[test]
fn a_manager_asked_call_is_approved_at_another_desk_only() {
    // The half of S3 that approves.
    let s = served_with("mcp_supervision_two_desks_approve", both_desks_mcp());
    let by_manager = waiting(&call_tool(
        &s,
        "manager",
        "dave",
        "sell_pet_tool",
        json!({ "id": 3, "price": 500 }),
    ));
    assert_eq!(
        refusal(&approve(&s, "manager", "carol", &by_manager["id"])),
        not_waiting(&by_manager["id"])
    );
    assert_eq!(
        approve(&s, "clerk", "alice", &by_manager["id"])["isError"],
        json!(false)
    );
    assert_eq!(pets(&s)[2].3, "sold");
}

#[test]
fn another_tenants_approver_cannot_approve() {
    // The half of S4 that approves: refused in another shop, made in the
    // shop it was asked in — and made there only.
    let s = tenanted("mcp_supervision_tenants_approve");
    let request = alpha_request(&s);
    assert_eq!(
        refusal(&call_in_shop(
            &s,
            in_shop("manager", "carol", "beta"),
            "approve_call",
            json!({ "id": request["id"] })
        )),
        not_waiting(&request["id"])
    );
    let approved = call_in_shop(
        &s,
        in_shop("manager", "carol", "alpha"),
        "approve_call",
        json!({ "id": request["id"] }),
    );
    assert_eq!(approved["isError"], json!(false), "{approved}");
    let names: Vec<(i32, String)> = database(&s)
        .query("SELECT id, name FROM pet ORDER BY id", &[])
        .expect("read the pets")
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(names, [(1, "Rexy".to_string()), (2, "Bella".to_string())]);
}

#[test]
fn mcp_supervision_manager_tools_list_fixture() {
    let s = served("mcp_supervision_manager_list");
    s.check_query_f(
        &format!("{FIXTURES}/tools_list_manager.yaml"),
        donat_conformance::Transport::Http,
    );
}

// ---------------------------------------------------- expiry, history, erasure

/// Every request as `(id, status)`, by id.
fn statuses(s: &donat_conformance::Running) -> Vec<(String, String)> {
    let mut statuses: Vec<(String, String)> = requests(s)
        .into_iter()
        .map(|request| (request.id, request.status))
        .collect();
    statuses.sort();
    statuses
}

/// Five requests of alice's, each made to look its age: a fresh one, one
/// past its expiry, one decided yesterday, one decided 31 days ago, and one
/// that expired 31 days ago. Their ids, in that order.
fn aged_requests(s: &donat_conformance::Running) -> [String; 5] {
    let ids: Vec<String> = (1..=5)
        .map(|n| {
            waiting(&call_tool(
                s,
                "clerk",
                "alice",
                "sell_pet_tool",
                json!({ "id": 2, "price": 400 + n }),
            ))["id"]
                .as_str()
                .expect("an id")
                .to_string()
        })
        .collect();
    database(s)
        .batch_execute(&format!(
            "UPDATE donat.approval_request SET created_at = now() - interval '8 days', \
                    expires_at = now() - interval '1 day' WHERE id = '{lapsed}';
             UPDATE donat.approval_request SET status = 'rejected', rejection = 'no', \
                    decided_at = now() - interval '1 day', decider_role = 'manager', \
                    decider_subject = 'carol' WHERE id = '{recent}';
             UPDATE donat.approval_request SET created_at = now() - interval '32 days', \
                    status = 'rejected', rejection = 'no', \
                    decided_at = now() - interval '31 days', decider_role = 'manager', \
                    decider_subject = 'carol' WHERE id = '{decided}';
             UPDATE donat.approval_request SET created_at = now() - interval '38 days', \
                    status = 'expired', expires_at = now() - interval '31 days' \
              WHERE id = '{expired}';",
            lapsed = ids[1],
            recent = ids[2],
            decided = ids[3],
            expired = ids[4],
        ))
        .expect("age the requests");
    [
        ids[0].clone(),
        ids[1].clone(),
        ids[2].clone(),
        ids[3].clone(),
        ids[4].clone(),
    ]
}

#[test]
fn an_expired_request_is_not_listed_and_the_sweep_removes_it() {
    // S17: a request past its expiry is neither listed nor approvable, and
    // the sweep marks it expired; a request decided or expired more than 30
    // days ago is removed. What is fresh, or decided yesterday, stays.
    let s = served_full(
        "mcp_supervision_sweep",
        served_mcp(),
        served_databases(),
        &[("DONAT_APPROVAL_SWEEP_SECONDS", "1")],
    );
    let [fresh, lapsed, recent, decided, expired] = aged_requests(&s);
    assert_eq!(
        pending_ids(&s, "manager", "carol"),
        std::slice::from_ref(&fresh)
    );
    assert_eq!(
        refusal(&approve(&s, "manager", "carol", &json!(lapsed))),
        not_waiting(&json!(lapsed))
    );

    // The sweep runs every second here: wait for what it does, woken by each
    // statement that changes the table, and not for the clock. The deadline
    // only bounds a sweep that never comes.
    use postgres::fallible_iterator::FallibleIterator;
    let mut watcher = database(&s);
    watcher
        .batch_execute(
            "CREATE OR REPLACE FUNCTION public.approval_request_swept() RETURNS trigger
               LANGUAGE plpgsql AS $$
             BEGIN
               PERFORM pg_notify('approval_request_swept', '');
               RETURN NULL;
             END $$;
             CREATE TRIGGER approval_request_swept AFTER UPDATE OR DELETE ON donat.approval_request
               FOR EACH STATEMENT EXECUTE FUNCTION public.approval_request_swept();
             LISTEN approval_request_swept;",
        )
        .expect("listen for the sweep");
    let mut wanted = vec![
        (fresh.clone(), "pending".to_string()),
        (lapsed.clone(), "expired".to_string()),
        (recent.clone(), "rejected".to_string()),
    ];
    wanted.sort();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while statuses(&s) != wanted {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            !left.is_zero(),
            "the sweep did not run: {:?} (removed: {decided}, {expired})",
            statuses(&s)
        );
        watcher
            .notifications()
            .timeout_iter(left)
            .next()
            .expect("wait for the sweep");
    }
    assert_eq!(pending_ids(&s, "manager", "carol"), [fresh]);
}

#[test]
fn donat_approvals_forget_expired_and_subject() {
    // The operator's side: list what is kept, forget what expired — the
    // sweep's statements, once — and forget one person in every role and
    // tenant. Deploy-time only.
    let s = served("mcp_supervision_cli");
    let [fresh, lapsed, recent, decided, expired] = aged_requests(&s);
    let bobs = waiting(&call_tool(
        &s,
        "clerk",
        "bob",
        "sell_pet_tool",
        json!({ "id": 3, "price": 500 }),
    ))["id"]
        .as_str()
        .unwrap()
        .to_string();

    let listed = donat_ok(&s, &["approvals", "list", "--source", "default"]);
    for id in [&fresh, &lapsed, &recent, &decided, &expired, &bobs] {
        assert!(listed.contains(id.as_str()), "{id} is listed:\n{listed}");
    }
    assert!(listed.contains("sell_pet_tool"), "{listed}");
    assert!(listed.contains("clerk alice"), "{listed}");
    assert!(
        !listed.contains("\"price\""),
        "arguments only when asked:\n{listed}"
    );
    let with_arguments = donat_ok(
        &s,
        &[
            "approvals",
            "list",
            "--source",
            "default",
            "--subject",
            "bob",
            "--arguments",
        ],
    );
    assert!(with_arguments.contains(&bobs), "{with_arguments}");
    assert!(
        !with_arguments.contains(&fresh),
        "only bob's:\n{with_arguments}"
    );
    assert!(
        with_arguments.contains("{\"id\":3,\"price\":500}"),
        "{with_arguments}"
    );

    let forgot = donat_ok(
        &s,
        &["approvals", "forget", "--source", "default", "--expired"],
    );
    assert!(forgot.contains("1 expired"), "{forgot}");
    assert!(forgot.contains("2 removed"), "{forgot}");
    let mut kept = vec![
        (fresh.clone(), "pending".to_string()),
        (lapsed.clone(), "expired".to_string()),
        (recent.clone(), "rejected".to_string()),
        (bobs.clone(), "pending".to_string()),
    ];
    kept.sort();
    assert_eq!(statuses(&s), kept);

    let refused = donat_refused(
        &s,
        &[
            "approvals",
            "forget",
            "--source",
            "default",
            "--subject",
            "alice",
        ],
    );
    assert!(
        refused.contains("`--confirm` has to repeat the subject"),
        "{refused}"
    );
    let refused = donat_refused(&s, &["approvals", "forget", "--source", "default"]);
    assert!(refused.contains("name what to forget"), "{refused}");
    let forgot = donat_ok(
        &s,
        &[
            "approvals",
            "forget",
            "--source",
            "default",
            "--subject",
            "alice",
            "--confirm",
            "alice",
        ],
    );
    assert!(forgot.contains("Forgot 3 request(s)."), "{forgot}");
    assert_eq!(statuses(&s), [(bobs, "pending".to_string())]);
}

/// Run `donat` with `args` against the suite's metadata and database.
fn donat_cli(s: &donat_conformance::Running, args: &[&str]) -> (bool, String) {
    let output = Command::new(engine_binary())
        .args(args)
        .arg("--metadata-dir")
        .arg(s.metadata_dir())
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .output()
        .expect("run donat");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

#[track_caller]
fn donat_ok(s: &donat_conformance::Running, args: &[&str]) -> String {
    let (ok, output) = donat_cli(s, args);
    assert!(ok, "donat {args:?} failed:\n{output}");
    output
}

#[track_caller]
fn donat_refused(s: &donat_conformance::Running, args: &[&str]) -> String {
    let (ok, output) = donat_cli(s, args);
    assert!(!ok, "donat {args:?} unexpectedly succeeded:\n{output}");
    output
}

#[test]
fn tenancy_erase_and_export_include_approval_requests() {
    // S18: a tenant's export carries its requests for approval, and its
    // erasure removes them in the same transaction as its rows. Another
    // tenant's are untouched.
    let s = tenanted("mcp_supervision_tenancy_cli");
    let alpha = alpha_request(&s);
    let beta = waiting(&call_in_shop(
        &s,
        in_shop("clerk", "bea", "beta"),
        "pets_update",
        json!({ "where": { "id": { "_eq": 2 } }, "set": { "name": "Belle" } }),
    ));

    let out = std::env::temp_dir().join(format!(
        "donat_tenancy_export_approvals_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&out);
    donat_ok(
        &s,
        &[
            "tenancy",
            "export",
            "--tenant",
            "alpha",
            "--out",
            out.to_str().expect("a UTF-8 path"),
        ],
    );
    let exported: Json = serde_json::from_str(
        &std::fs::read_to_string(out.join("donat.approval_request.json"))
            .expect("the requests are exported beside the tables"),
    )
    .expect("the export is JSON");
    let exported = exported.as_array().expect("a list of rows");
    assert_eq!(exported.len(), 1, "{exported:?}");
    assert_eq!(exported[0]["id"], alpha["id"]);
    assert_eq!(exported[0]["tenant"], json!("alpha"));
    assert_eq!(exported[0]["requester_subject"], json!("alice"));
    assert_eq!(requests(&s).len(), 2, "exporting removed nothing");

    // A person's own account at a company MCP server (spec 021 §3) is kept
    // with their tenant; erasing the tenant removes it, and leaves another
    // tenant's person and the deployment's own credential alone.
    let mut credentials = database(&s);
    for (tenant, holder) in [("alpha", "alice"), ("beta", "bea"), ("", "")] {
        credentials
            .execute(
                "INSERT INTO donat.connector_credential (source, connector, instance, subject, \
                 holder_tenant, holder, access_token, access_expires_at, scopes, token_origin) \
                 VALUES ('default', 'mcp', 'jira', 'acct', $1, $2, '\\x00'::bytea, now(), \
                 '{read}', 'https://auth.example/token')",
                &[&tenant, &holder],
            )
            .expect("seed an upstream credential");
    }

    database(&s)
        .execute("UPDATE shop SET status = 'closed' WHERE id = 'alpha'", &[])
        .expect("stop serving alpha");
    let erased = donat_ok(
        &s,
        &[
            "tenancy",
            "erase",
            "--tenant",
            "alpha",
            "--confirm",
            "alpha",
        ],
    );
    let line = erased
        .lines()
        .find(|line| line.contains("donat.approval_request"))
        .unwrap_or_else(|| panic!("the requests are reported:\n{erased}"));
    assert_eq!(line.split_whitespace().last(), Some("1"), "{erased}");
    let left: Vec<String> = requests(&s).into_iter().map(|request| request.id).collect();
    assert_eq!(left, [beta["id"].as_str().unwrap()]);

    let line = erased
        .lines()
        .find(|line| line.contains("donat.connector_credential"))
        .unwrap_or_else(|| panic!("the person's credential is reported:\n{erased}"));
    assert_eq!(line.split_whitespace().last(), Some("1"), "{erased}");
    let holders: Vec<(String, String)> = credentials
        .query(
            "SELECT holder_tenant, holder FROM donat.connector_credential ORDER BY 1, 2",
            &[],
        )
        .expect("read the credentials")
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(
        holders,
        [
            (String::new(), String::new()),
            ("beta".to_string(), "bea".to_string())
        ]
    );
}

// ------------------------------------------------- what the review found

/// The engine's own login, in the served deployment: the signing key and the
/// public URL its sessions name. The harness's hook still answers every
/// request that carries no session of the engine's.
const AUTH_ENV: [(&str, &str); 2] = [
    ("DONAT_AUTH_PUBLIC_URL", "http://127.0.0.1:0"),
    (
        "DONAT_AUTH_SESSION_KEY",
        "conformance-session-signing-key-0123456789abcdef",
    ),
];

/// Invite `email` as `role` with the user id `user_id`, accept the
/// invitation, and return the session cookie the engine set.
fn signed_in(s: &donat_conformance::Running, email: &str, role: &str, user_id: &str) -> String {
    use donat_conformance::browser::{client, cookie_pair};
    let output = Command::new(engine_binary())
        .args([
            "auth",
            "invite",
            "--email",
            email,
            "--role",
            role,
            "--user-id",
            user_id,
        ])
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_AUTH_PUBLIC_URL", AUTH_ENV[0].1)
        .output()
        .expect("run donat auth invite");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    let id = printed
        .lines()
        .find_map(|line| line.strip_prefix("invitation: "))
        .and_then(|link| link.rsplit_once('/'))
        .map(|(_, id)| id.to_string())
        .unwrap_or_else(|| panic!("an invitation link in {printed:?}"));
    let accepted = client()
        .post(format!("{}/auth/invitation/{id}", s.base_url()))
        .json(&json!({ "password": "correct horse battery staple" }))
        .send()
        .expect("the engine responds");
    assert_eq!(
        accepted.status().as_u16(),
        200,
        "the invitation is accepted"
    );
    cookie_pair(&accepted, "donat_session").expect("accepting signs the person in")
}

/// `tools/call` of `name` with the engine's own session `cookie`.
#[track_caller]
fn call_signed_in(
    s: &donat_conformance::Running,
    cookie: &str,
    name: &str,
    arguments: Json,
) -> Json {
    call_tool_with(s, &[("Cookie", cookie)], name, arguments)
}

#[test]
fn an_approved_call_does_not_run_for_a_person_the_engine_has_locked_out_since() {
    // F1: alice signs in through the engine's own login and asks to sell
    // Bella. Before a manager approves, her row is blocked, given another
    // role, or has its sessions ended — every one of which ends a live
    // session of hers. The approval is refused, nothing is written, and the
    // request still waits. Left alone, the same request is made.
    for (change, suite) in [
        (None, "mcp_supervision_standing_kept"),
        (
            Some("UPDATE donat.auth_user SET blocked = true"),
            "mcp_supervision_standing_blocked",
        ),
        (
            Some("UPDATE donat.auth_user SET user_role = 'auditor'"),
            "mcp_supervision_standing_role",
        ),
        (
            Some("UPDATE donat.auth_user SET sessions_valid_after = now() + interval '1 second'"),
            "mcp_supervision_standing_ended",
        ),
    ] {
        let s = served_full(suite, served_mcp(), served_databases(), &AUTH_ENV);
        let cookie = signed_in(&s, "alice@example.test", "clerk", "alice");
        let sale = waiting(&call_signed_in(
            &s,
            &cookie,
            "sell_pet_tool",
            json!({ "id": 2, "price": 420 }),
        ));
        let kept: (Option<String>, Option<i64>) = database(&s)
            .query_one(
                "SELECT engine_user_id, engine_issued_at FROM donat.approval_request",
                &[],
            )
            .map(|row| (row.get(0), row.get(1)))
            .expect("read the request");
        assert_eq!(kept.0.as_deref(), Some("alice"), "{suite}");
        assert!(
            kept.1.is_some(),
            "{suite}: the session's issue time is kept"
        );
        let before = pets(&s);
        let Some(change) = change else {
            let approved = approve(&s, "manager", "carol", &sale["id"]);
            assert_eq!(approved["isError"], json!(false), "{approved}");
            assert_eq!(pets(&s)[1].3, "sold");
            continue;
        };
        database(&s).batch_execute(change).expect("change the row");
        let refused = approve(&s, "manager", "carol", &sale["id"]);
        assert_eq!(
            refusal(&refused),
            session_ended_since(&sale["id"]),
            "{suite}"
        );
        assert_eq!(pets(&s), before, "{suite}: nothing was written");
        assert_eq!(decision(&s, &sale["id"]).0, "pending", "{suite}");
    }
}

#[test]
fn a_session_the_engine_did_not_issue_keeps_no_standing_to_check() {
    // F1: a request a hook answered names no row of the engine's, so nothing
    // about a row is kept and nothing is read at approval.
    let s = served("mcp_supervision_standing_hook");
    waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
    ));
    let kept: (Option<String>, Option<i64>, Option<String>) = database(&s)
        .query_one(
            "SELECT engine_user_id, engine_issued_at, engine_tenant FROM donat.approval_request",
            &[],
        )
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .expect("read the request");
    assert_eq!(kept, (None, None, None));
    assert_eq!(kept_credentials(&s), (None, None));
}

/// What `approve_call` answers for a call whose asking session has ended
/// since it was asked.
fn session_ended_since(id: &Json) -> String {
    format!(
        "call `{}` cannot run: the session it was asked under has ended since — the account of the person who asked was blocked, given another role or tenant, or signed out everywhere, or the connection or access key it was asked through was ended",
        id.as_str().expect("an id")
    )
}

/// Where the conformance MCP client is sent back to, and the PKCE pair it
/// holds.
const OAUTH_REDIRECT: &str = "http://localhost:33418/callback";
const OAUTH_VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const OAUTH_CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

/// An MCP client connected by the person whose session is `cookie`, through
/// the engine's authorization server — registered, approved on the consent
/// screen, its code exchanged: `(client id, tokens, connection id)`.
fn connected_client(s: &donat_conformance::Running, cookie: &str) -> (String, Json, String) {
    use donat_conformance::browser::{client, query_of};
    let base = s.base_url();
    let registered: Json = client()
        .post(format!("{base}/oauth/register"))
        .json(&json!({ "client_name": "Conformance Agent", "redirect_uris": [OAUTH_REDIRECT] }))
        .send()
        .expect("register responds")
        .json()
        .expect("a JSON body");
    let client_id = registered["client_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a client id: {registered}"))
        .to_string();
    let approved = client()
        .post(format!("{base}/oauth/authorize"))
        .header(reqwest::header::COOKIE, cookie)
        .json(&json!({
            "response_type": "code",
            "client_id": client_id,
            "redirect_uri": OAUTH_REDIRECT,
            "code_challenge": OAUTH_CHALLENGE,
            "code_challenge_method": "S256",
            "state": "client-state",
            "approve": true
        }))
        .send()
        .expect("authorize responds");
    assert_eq!(approved.status().as_u16(), 200, "the person approves");
    let approved: Json = approved.json().expect("a JSON body");
    let code = query_of(approved["redirect_to"].as_str().expect("a redirect"))
        .get("code")
        .expect("a code")
        .clone();
    let tokens: Json = client()
        .post(format!("{base}/oauth/token"))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("client_id", client_id.as_str()),
            ("redirect_uri", OAUTH_REDIRECT),
            ("code_verifier", OAUTH_VERIFIER),
        ])
        .send()
        .expect("token responds")
        .json()
        .expect("a JSON body");
    assert!(tokens["access_token"].is_string(), "{tokens}");
    let listed: Json = client()
        .get(format!("{base}/auth/applications"))
        .header(reqwest::header::COOKIE, cookie)
        .send()
        .expect("applications responds")
        .json()
        .expect("a JSON body");
    let grant = listed["applications"][0]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("the connection is listed: {listed}"))
        .to_string();
    (client_id, tokens, grant)
}

/// The connection and the access key a waiting request was kept with.
fn kept_credentials(s: &donat_conformance::Running) -> (Option<String>, Option<String>) {
    database(s)
        .query_one(
            "SELECT engine_grant_id::text, engine_key_id::text FROM donat.approval_request",
            &[],
        )
        .map(|row| (row.get(0), row.get(1)))
        .expect("read the request")
}

#[test]
fn an_approved_call_does_not_run_once_the_connection_it_was_asked_through_has_ended() {
    // alice connects an MCP client, and her agent asks through it to sell
    // Bella. Before a manager approves, the connection ends — alice ends it
    // from her list of applications, or the client revokes its own token. Her
    // own row still stands; the session the call was asked under does not.
    // The approval is refused, nothing is written, and the request still
    // waits. Left alone, the same request is made.
    for (ending, suite) in [
        (None, "mcp_supervision_grant_kept"),
        (Some("applications"), "mcp_supervision_grant_ended"),
        (Some("revoke"), "mcp_supervision_grant_revoked"),
    ] {
        use donat_conformance::browser::client;
        let s = served_full(suite, served_mcp(), served_databases(), &AUTH_ENV);
        let cookie = signed_in(&s, "alice@example.test", "clerk", "alice");
        let (client_id, tokens, grant) = connected_client(&s, &cookie);
        let bearer = format!("Bearer {}", tokens["access_token"].as_str().unwrap());
        let sale = waiting(&call_tool_with(
            &s,
            &[("Authorization", &bearer)],
            "sell_pet_tool",
            json!({ "id": 2, "price": 420 }),
        ));
        assert_eq!(
            kept_credentials(&s),
            (Some(grant.clone()), None),
            "{suite}: the connection is kept"
        );
        let (before, audited) = (pets(&s), audits(&s, 2));
        match ending {
            None => {
                let approved = approve(&s, "manager", "carol", &sale["id"]);
                assert_eq!(approved["isError"], json!(false), "{approved}");
                assert_eq!(pets(&s)[1].3, "sold");
                assert_eq!(decision(&s, &sale["id"]).0, "executed");
                continue;
            }
            Some("applications") => {
                let ended = client()
                    .delete(format!("{}/auth/applications/{grant}", s.base_url()))
                    .header(reqwest::header::COOKIE, &cookie)
                    .send()
                    .expect("the engine responds");
                assert_eq!(ended.status().as_u16(), 204, "{suite}");
            }
            Some(_) => {
                let revoked = client()
                    .post(format!("{}/oauth/revoke", s.base_url()))
                    .form(&[
                        ("token", tokens["refresh_token"].as_str().unwrap()),
                        ("client_id", client_id.as_str()),
                    ])
                    .send()
                    .expect("the engine responds");
                assert_eq!(revoked.status().as_u16(), 200, "{suite}");
                assert_eq!(
                    count(&s, "donat.auth_grant"),
                    0,
                    "{suite}: the connection ended"
                );
            }
        }
        let refused = approve(&s, "manager", "carol", &sale["id"]);
        assert_eq!(
            refusal(&refused),
            session_ended_since(&sale["id"]),
            "{suite}"
        );
        assert_eq!(pets(&s), before, "{suite}: nothing was written");
        assert_eq!(
            audits(&s, 2),
            audited,
            "{suite}: the database changed nothing"
        );
        assert_eq!(decision(&s, &sale["id"]).0, "pending", "{suite}");
    }
}

#[test]
fn an_approved_call_does_not_run_once_the_access_key_it_was_asked_with_has_ended() {
    // alice issues herself an access key, and her agent asks with it to sell
    // Bella. Before a manager approves, the key ends — alice revokes it, or
    // its row reaches its expiry. Her own row still stands; the key the call
    // was asked with does not. The approval is refused, nothing is written,
    // and the request still waits. Left alone, the same request is made.
    for (ending, suite) in [
        (None, "mcp_supervision_key_kept"),
        (Some("revoke"), "mcp_supervision_key_revoked"),
        (Some("expire"), "mcp_supervision_key_expired"),
    ] {
        use donat_conformance::browser::client;
        let s = served_full(suite, served_mcp(), served_databases(), &AUTH_ENV);
        let cookie = signed_in(&s, "alice@example.test", "clerk", "alice");
        let issued = client()
            .post(format!("{}/auth/keys", s.base_url()))
            .header(reqwest::header::COOKIE, &cookie)
            .json(&json!({ "name": "agent", "expires_in_days": 30 }))
            .send()
            .expect("the engine responds");
        assert_eq!(issued.status().as_u16(), 201, "{suite}: a key is issued");
        let issued: Json = issued.json().expect("a JSON body");
        let key_id = issued["id"].as_str().expect("an id").to_string();
        let bearer = format!("Bearer {}", issued["key"].as_str().expect("the key"));
        let sale = waiting(&call_tool_with(
            &s,
            &[("Authorization", &bearer)],
            "sell_pet_tool",
            json!({ "id": 2, "price": 420 }),
        ));
        assert_eq!(
            kept_credentials(&s),
            (None, Some(key_id.clone())),
            "{suite}: the key is kept"
        );
        let (before, audited) = (pets(&s), audits(&s, 2));
        match ending {
            None => {
                let approved = approve(&s, "manager", "carol", &sale["id"]);
                assert_eq!(approved["isError"], json!(false), "{approved}");
                assert_eq!(pets(&s)[1].3, "sold");
                assert_eq!(decision(&s, &sale["id"]).0, "executed");
                continue;
            }
            Some("revoke") => {
                let revoked = client()
                    .delete(format!("{}/auth/keys/{key_id}", s.base_url()))
                    .header(reqwest::header::COOKIE, &cookie)
                    .send()
                    .expect("the engine responds");
                assert!(
                    revoked.status().is_success(),
                    "{suite}: {}",
                    revoked.status()
                );
            }
            Some(_) => {
                database(&s)
                    .execute(
                        "UPDATE donat.auth_key SET created_at = now() - interval '2 seconds', \
                                expires_at = now() - interval '1 second' \
                          WHERE key_id = $1::text::uuid",
                        &[&key_id],
                    )
                    .expect("expire the key");
            }
        }
        let refused = approve(&s, "manager", "carol", &sale["id"]);
        assert_eq!(
            refusal(&refused),
            session_ended_since(&sale["id"]),
            "{suite}"
        );
        assert_eq!(pets(&s), before, "{suite}: nothing was written");
        assert_eq!(
            audits(&s, 2),
            audited,
            "{suite}: the database changed nothing"
        );
        assert_eq!(decision(&s, &sale["id"]).0, "pending", "{suite}");
    }
}

#[test]
fn an_argument_with_more_decimal_places_than_its_column_keeps_is_refused() {
    // F2: `price` is numeric(10,2) and the condition is `price >= 400.00`.
    // 399.995 is under the threshold, and Postgres would store it as 400.00:
    // the condition would wave through a sale it should have held. The call
    // is refused before the condition is judged, and so is its preview.
    let s = served("mcp_supervision_scale");
    let before = pets(&s);
    for price in [json!(399.995), json!("399.995"), json!(399.9951)] {
        let refused = call_tool(
            &s,
            "clerk",
            "alice",
            "sell_pet_tool",
            json!({ "id": 1, "price": price }),
        );
        assert_eq!(
            refusal(&refused),
            "argument `price` has more decimal places than the call keeps (at most 2). Nothing was done.",
            "{price}"
        );
        assert_eq!(
            refusal(&preview(
                &s,
                "sell_pet_tool",
                json!({ "id": 1, "price": price })
            )),
            "argument `price` has more decimal places than the call keeps (at most 2). Nothing was done."
        );
    }
    assert_eq!(pets(&s), before, "nothing was sold");
    assert_eq!(requests(&s), vec![], "nothing waits");
    // Trailing zeros are not places the column loses.
    let made = call_tool(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 1, "price": 350.000 }),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
}

#[test]
fn a_preview_of_a_call_that_would_wait_runs_nothing_and_shows_no_result() {
    // F4: every insert of a pet waits for a manager. What the insert would
    // return — the row it makes — exists only after the write, and a preview
    // that showed it would show what the approval is there to hold. The
    // preview says the call would wait, and runs nothing.
    let mcp = served_mcp().replace(
        "      - { operation: insert, name: pets_insert, description: Add a pet., permissions: [clerk] }\n",
        "      - operation: insert\n        name: pets_insert\n        description: Add a pet.\n        permissions: [clerk]\n        approval: { by: [manager] }\n",
    );
    assert_ne!(mcp, served_mcp());
    let databases = served_databases().replace(
        "      update_permissions:\n",
        "        - role: manager\n          permission:\n            columns: [id, name, price, status]\n            check: {}\n            set: { owner: x-donat-user-id }\n      update_permissions:\n",
    );
    assert_ne!(databases, served_databases());
    let s = served_variant("mcp_supervision_preview_waits", mcp, databases);
    let effects = side_effects(&s);
    let previewed = previewed(&preview(
        &s,
        "pets_insert",
        json!({ "objects": [{ "id": 4, "name": "Kit", "price": 80, "status": "available" }], "returning": ["id", "owner"] }),
    ));
    assert_eq!(
        previewed,
        json!({
            "tool": "pets_insert",
            "committed": false,
            "result": null,
            "approval": { "by": ["manager"], "condition": null },
        })
    );
    assert_eq!(side_effects(&s), effects, "nothing ran");
    assert_eq!(pets(&s).len(), 3);
}

/// The calls one page of `list_pending_calls` lists, and the cursor it hands
/// back.
#[track_caller]
fn pending_page(s: &donat_conformance::Running, arguments: Json) -> (Vec<String>, Option<String>) {
    let result = call_tool(s, "manager", "carol", "list_pending_calls", arguments);
    let ids = listed(&result)
        .iter()
        .map(|call| call["id"].as_str().expect("an id").to_string())
        .collect();
    let next = result["structuredContent"]["next"]
        .as_str()
        .map(str::to_string);
    (ids, next)
}

#[test]
fn a_waiting_call_that_no_longer_proves_does_not_hide_the_ones_after_it() {
    // F5: the oldest waiting call no longer proves after a redeploy. A page
    // of one used to read that row, drop it, and show nothing — the call
    // after it was never reached. The cursor is taken before the re-proof,
    // so the next page goes on past the stale row.
    let mut s = served("mcp_supervision_pending_cursor");
    let (sale, renaming) = two_requests(&s);
    s.restart_with(|metadata| {
        let query = &mut metadata.query_collections[0].definition.queries[0];
        assert_eq!(query.name, "SellPet");
        query.query = "mutation ($id: Int!, $price: numeric!, $note: String!) { update_pet_by_pk(pk_columns: {id: $id}, _set: {status: $note, price: $price}) { id } }".to_string();
    });
    let (first, next) = pending_page(&s, json!({ "limit": 1 }));
    assert_eq!(first, Vec::<String>::new(), "the stale sale is left out");
    let next = next.expect("a cursor past the stale row");
    let (second, next) = pending_page(&s, json!({ "limit": 1, "after": next }));
    assert_eq!(second, [renaming["id"].as_str().unwrap()]);
    let (third, last) = pending_page(&s, json!({ "limit": 1, "after": next.expect("a cursor") }));
    assert_eq!(third, Vec::<String>::new());
    assert_eq!(last, None, "nothing is left");
    assert_ne!(sale["id"], renaming["id"]);
}

#[test]
fn paging_through_list_pending_calls_returns_every_waiting_call_once() {
    let s = served("mcp_supervision_pending_pages");
    let ids: Vec<String> = (0..5)
        .map(|n| {
            waiting(&call_tool(
                &s,
                "clerk",
                "alice",
                "pets_update",
                json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": format!("Rex {n}") } }),
            ))["id"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    let mut pages = 0;
    loop {
        let mut arguments = json!({ "limit": 2 });
        if let Some(cursor) = &after {
            arguments["after"] = json!(cursor);
        }
        let (page, next) = pending_page(&s, arguments);
        seen.extend(page);
        pages += 1;
        match next {
            Some(cursor) => after = Some(cursor),
            None => break,
        }
        assert!(pages < 10, "paging ends");
    }
    assert_eq!(seen, ids, "every call once, oldest first");
    let refused = call_tool(
        &s,
        "manager",
        "carol",
        "list_pending_calls",
        json!({ "after": "not a cursor" }),
    );
    assert_eq!(
        refusal(&refused),
        "after must be the `next` a previous list_pending_calls returned"
    );
}

#[test]
fn a_person_keeps_at_most_a_hundred_calls_waiting() {
    // F5: a ceiling on what one person has waiting, as store_query has one
    // on what one person stores. The same call again still answers with the
    // request that waits; a new one past the ceiling is refused.
    let s = served("mcp_supervision_ceiling");
    let mut first = None;
    for n in 0..100 {
        let request = waiting(&call_tool(
            &s,
            "clerk",
            "alice",
            "pets_update",
            json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": format!("Rex {n}") } }),
        ));
        first.get_or_insert(request);
    }
    let refused = call_tool(
        &s,
        "clerk",
        "alice",
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rex 100" } }),
    );
    assert_eq!(
        refusal(&refused),
        "this call needs approval, and you already have 100 calls waiting for a decision; wait until one is decided. Nothing was done."
    );
    assert_eq!(requests(&s).len(), 100);
    let again = waiting(&call_tool(
        &s,
        "clerk",
        "alice",
        "pets_update",
        json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "Rex 0" } }),
    ));
    assert_eq!(Some(again), first);
    // Somebody else is not held to alice's ceiling.
    waiting(&call_tool(
        &s,
        "clerk",
        "bob",
        "pets_update",
        json!({ "where": { "id": { "_eq": 3 } }, "set": { "name": "Shade" } }),
    ));
}

#[test]
fn arguments_that_are_too_large_or_hold_what_a_reader_cannot_see_are_not_kept() {
    // F5: what waits is shown to the approver's agent. It is bounded, and
    // nothing in it is invisible.
    let s = served("mcp_supervision_argument_bounds");
    let big = json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": "x".repeat(20_000) } });
    let bytes = serde_json::to_vec(&big).expect("encodes").len();
    assert_eq!(
        refusal(&call_tool(&s, "clerk", "alice", "pets_update", big)),
        format!(
            "this call needs approval, and its arguments are too large to keep ({bytes} bytes; at most 16384). Nothing was done."
        )
    );
    for (name, said) in [
        (
            "Rex\u{200b}y",
            "arguments contains an invisible character (U+200B)",
        ),
        (
            "Rex\u{202e}y",
            "arguments contains a control or bidirectional formatting character",
        ),
    ] {
        assert_eq!(
            refusal(&call_tool(
                &s,
                "clerk",
                "alice",
                "pets_update",
                json!({ "where": { "id": { "_eq": 1 } }, "set": { "name": name } }),
            )),
            format!(
                "this call needs approval, and the person who decides could not read it: {said}. Nothing was done."
            )
        );
    }
    assert_eq!(requests(&s), vec![]);
}

#[test]
fn a_transient_database_error_leaves_the_call_waiting() {
    // F8: a lock the call cannot get in time is not a refusal of the call.
    // The request is left waiting and the approver is told to try again;
    // once the lock is free, the same approval makes the call.
    let s = served("mcp_supervision_transient");
    let (_, renaming) = two_requests(&s);
    database(&s)
        .batch_execute(
            "CREATE FUNCTION pet_waits() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN
               PERFORM set_config('lock_timeout', '200ms', true);
               PERFORM pg_advisory_xact_lock(4242);
               RETURN NEW;
             END $$;
             CREATE TRIGGER pet_waits BEFORE UPDATE ON pet
               FOR EACH ROW EXECUTE FUNCTION pet_waits();",
        )
        .expect("a trigger that takes a lock");
    let mut holder = database(&s);
    holder
        .batch_execute("SELECT pg_advisory_lock(4242)")
        .expect("hold the lock");
    let before = pets(&s);
    let busy = approve(&s, "manager", "carol", &renaming["id"]);
    assert_eq!(
        refusal(&busy),
        format!(
            "call `{}` could not run just now: the database was busy (55P03). Nothing was written and it still waits; approve it again in a moment",
            renaming["id"].as_str().unwrap()
        )
    );
    assert_eq!(pets(&s), before);
    assert_eq!(decision(&s, &renaming["id"]).0, "pending");
    holder
        .batch_execute("SELECT pg_advisory_unlock(4242)")
        .expect("release the lock");
    let approved = approve(&s, "manager", "carol", &renaming["id"]);
    assert_eq!(approved["isError"], json!(false), "{approved}");
    assert_eq!(pets(&s)[0].1, "Rexy");
}

#[test]
fn forgetting_a_person_erases_them_from_what_they_decided_and_can_be_one_tenants() {
    // F9: a person who decided is named by the requests they decided. Their
    // erasure clears that name too; who decided is still recorded by role.
    let s = served("mcp_supervision_forget_decider");
    let (sale, renaming) = two_requests(&s);
    let approved = approve(&s, "manager", "carol", &sale["id"]);
    assert_eq!(approved["isError"], json!(false), "{approved}");
    reject(&s, "manager", "carol", &renaming["id"], "not now");
    let forgot = donat_ok(
        &s,
        &[
            "approvals",
            "forget",
            "--source",
            "default",
            "--subject",
            "carol",
            "--confirm",
            "carol",
        ],
    );
    assert!(
        forgot.contains("Forgot 0 request(s). Cleared the decider of 2."),
        "{forgot}"
    );
    assert_eq!(
        decision(&s, &sale["id"]),
        ("executed".to_string(), Some("manager".to_string()), None)
    );
    assert_eq!(
        decision(&s, &renaming["id"]),
        ("rejected".to_string(), Some("manager".to_string()), None)
    );
    let mine = listed(&my_calls(&s, "clerk", "alice", json!({ "id": sale["id"] })));
    assert_eq!(
        mine[0]["decided_by"],
        json!({ "role": "manager", "subject": null })
    );
}

#[test]
fn forgetting_a_person_in_one_tenant_leaves_them_in_another() {
    let s = tenanted("mcp_supervision_forget_tenant");
    let alpha = alpha_request(&s);
    let beta = waiting(&call_in_shop(
        &s,
        in_shop("clerk", "alice", "beta"),
        "pets_update",
        json!({ "where": { "id": { "_eq": 2 } }, "set": { "name": "Belle" } }),
    ));
    let forgot = donat_ok(
        &s,
        &[
            "approvals",
            "forget",
            "--source",
            "default",
            "--subject",
            "alice",
            "--confirm",
            "alice",
            "--tenant",
            "alpha",
        ],
    );
    assert!(
        forgot.contains("Forgot 1 request(s). Cleared the decider of 0."),
        "{forgot}"
    );
    let left: Vec<String> = requests(&s).into_iter().map(|request| request.id).collect();
    assert_eq!(left, [beta["id"].as_str().unwrap()]);
    assert_ne!(alpha["id"], beta["id"]);
}

#[test]
fn the_same_call_under_a_changed_session_runs_under_the_newer_one() {
    // F10: alice asks, then asks the same again after her token changed. One
    // request waits, and it holds the session she asked with last: the call
    // would otherwise run under claims her token no longer carries.
    let s = served("mcp_supervision_refresh");
    let ask = |desk: &str| {
        waiting(&call_tool_with(
            &s,
            &[
                ("X-Donat-Role", "clerk"),
                ("X-Donat-User-Id", "alice"),
                ("X-Donat-Desk", desk),
            ],
            "sell_pet_tool",
            json!({ "id": 2, "price": 420 }),
        ))
    };
    let first = ask("front");
    let again = ask("back");
    assert_eq!(again["id"], first["id"], "one request");
    let kept = requests(&s);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].session["x-donat-desk"], json!("back"));
    // The same session again changes nothing.
    assert_eq!(ask("back")["id"], first["id"]);
}

/// The tenanted stand with in-tenant grants governing `manager`, and no grant
/// for anybody.
fn tenanted_with_grants(suite: &str) -> donat_conformance::Running {
    let mut s = tenanted(suite);
    database(&s)
        .batch_execute(
            "CREATE TABLE iam_grant (
               id SERIAL PRIMARY KEY,
               tenant_id TEXT NOT NULL,
               user_id TEXT NOT NULL,
               action TEXT NOT NULL
             );",
        )
        .expect("the grant relation");
    s.restart_with(|metadata| {
        // Tracked, so a permission decides who reads it; scoped by the
        // tenant like every tracked table here.
        metadata.sources[0].tables.push(
            serde_json::from_value(json!({
                "table": { "schema": "public", "name": "iam_grant" },
                "select_permissions": [
                    { "role": "manager", "permission": { "columns": "*", "filter": {} } }
                ]
            }))
            .expect("the grant relation's entry"),
        );
        metadata.iam = Some(
            serde_json::from_value(json!({
                "source": "default",
                "grants": {
                    "table": { "schema": "public", "name": "iam_grant" },
                    "subject": { "column": "user_id", "variable": "X-Donat-User-Id" },
                    "tenant": { "column": "tenant_id" },
                    "action": { "column": "action" }
                },
                "governed_roles": ["manager"]
            }))
            .expect("the grants declaration"),
        );
    });
    s
}

#[test]
fn an_approver_s_in_tenant_grants_are_not_consulted() {
    // F6, as ADR 019 now says: "could make the call" is the approver's
    // compiled role, planned under their session. A grant is enforced when a
    // statement of the approver's runs, and the approved call runs as the
    // person who asked, so a governed manager who holds no grant in alpha
    // still approves alpha's call — and the call is held to alice's grants,
    // not the manager's.
    let s = tenanted_with_grants("mcp_supervision_grants");
    let request = alpha_request(&s);
    let approved = call_in_shop(
        &s,
        in_shop("manager", "carol", "alpha"),
        "approve_call",
        json!({ "id": request["id"] }),
    );
    assert_eq!(approved["isError"], json!(false), "{approved}");
    let renamed: String = database(&s)
        .query_one("SELECT name FROM pet WHERE id = 1", &[])
        .expect("read Rex")
        .get(0);
    assert_eq!(renamed, "Rexy");
}

// ------------------------------------------- asking the person (spec 017)

/// `tools/call` of `name` in revision 2026-07-28 as `role`/`subject`, from a
/// client declaring `capabilities`, with `responses` as `inputResponses`
/// when there are any; the JSON-RPC `result`.
#[track_caller]
fn call_modern(
    s: &donat_conformance::Running,
    role: &str,
    subject: &str,
    name: &str,
    arguments: Json,
    capabilities: Json,
    responses: Option<Json>,
) -> Json {
    let mut params = json!({
        "name": name,
        "arguments": arguments,
        "_meta": { "io.modelcontextprotocol/clientCapabilities": capabilities }
    });
    if let Some(responses) = responses {
        params["inputResponses"] = responses;
    }
    let (status, response, _) = s.post_modern("tools/call", params, &as_person(role, subject));
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

/// The reason kept with each request, oldest first.
fn reasons(s: &donat_conformance::Running) -> Vec<Option<String>> {
    database(s)
        .query(
            "SELECT reason FROM donat.approval_request ORDER BY created_at, id",
            &[],
        )
        .expect("read the reasons")
        .iter()
        .map(|row| row.get(0))
        .collect()
}

#[test]
fn a_client_that_can_ask_has_the_person_confirm_before_a_request_is_kept() {
    let s = served("mcp_supervision_elicit");
    let form = json!({ "elicitation": { "form": {} } });
    let sale = json!({ "id": 2, "price": 420 });
    let pets_before = pets(&s);

    // Asked first: what would be done, who decides and why, and room for a
    // reason. Nothing is kept, and no state is issued to carry.
    let asked = call_modern(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        sale.clone(),
        form.clone(),
        None,
    );
    assert_eq!(asked["resultType"], json!("input_required"), "{asked}");
    assert!(asked.get("requestState").is_none(), "{asked}");
    let request = &asked["inputRequests"]["approval"];
    assert_eq!(request["method"], json!("elicitation/create"), "{asked}");
    assert_eq!(request["params"]["mode"], json!("form"));
    assert_eq!(
        request["params"]["message"],
        json!(format!(
            "Your agent asks to call sell_pet_tool with {{\"id\":2,\"price\":420}}. It needs approval by manager, because {CONDITION}. Send it to them for a decision?"
        ))
    );
    assert_eq!(
        request["params"]["requestedSchema"]["properties"]["reason"]["type"],
        json!("string")
    );
    assert_eq!(
        requests(&s),
        vec![],
        "nothing is kept before the person answers"
    );

    // Declined: nothing is made and nothing waits.
    let declined = call_modern(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        sale.clone(),
        form.clone(),
        Some(json!({ "approval": { "action": "decline" } })),
    );
    assert_eq!(declined["isError"], json!(false), "{declined}");
    assert_eq!(declined["resultType"], json!("complete"));
    assert_eq!(
        declined["structuredContent"]["approval"],
        json!({ "status": "not_sent", "by": ["manager"] })
    );
    assert_eq!(requests(&s), vec![]);

    // A reason the engine cannot keep is asked again, saying why.
    let again = call_modern(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        sale.clone(),
        form.clone(),
        Some(json!({ "approval": { "action": "accept", "content": { "reason": "a\u{0007}b" } } })),
    );
    assert_eq!(again["resultType"], json!("input_required"), "{again}");
    assert!(
        again["inputRequests"]["approval"]["params"]["message"]
            .as_str()
            .unwrap()
            .starts_with("The reason must be plain text. Your agent asks"),
        "{again}"
    );
    assert_eq!(requests(&s), vec![]);

    // Confirmed with a reason: kept, with it, and shown to who decides.
    let kept = waiting(&call_modern(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        sale.clone(),
        form.clone(),
        Some(
            json!({ "approval": { "action": "accept", "content": { "reason": "  The buyer pays cash today  " } } }),
        ),
    ));
    assert_eq!(
        reasons(&s),
        vec![Some("The buyer pays cash today".to_string())]
    );
    assert_eq!(pets(&s), pets_before, "the pet is not sold");
    let pending = pending_for(&s, "manager", "carol");
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0]["id"], kept["id"]);
    assert_eq!(pending[0]["reason"], json!("The buyer pays cash today"));
    let mine = listed(&my_calls(&s, "clerk", "alice", json!({})));
    assert_eq!(mine[0]["reason"], json!("The buyer pays cash today"));

    // Confirmed without a reason: kept, with none.
    waiting(&call_modern(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 1, "price": 500 }),
        form.clone(),
        Some(json!({ "approval": { "action": "accept", "content": {} } })),
    ));
    assert_eq!(
        reasons(&s),
        vec![Some("The buyer pays cash today".to_string()), None]
    );
    let pending = pending_for(&s, "manager", "carol");
    assert!(pending[1].get("reason").is_none(), "{pending:?}");

    // A call that needs no approval is not asked about.
    let made = call_modern(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 1, "price": 350 }),
        form,
        None,
    );
    assert_eq!(made["resultType"], json!("complete"), "{made}");
    assert_eq!(made["isError"], json!(false), "{made}");
}

#[test]
fn a_supervised_tool_is_never_asked_for_a_missing_argument() {
    // Two questions in a row would need state the engine does not issue: a
    // supervised call missing an argument is refused as it always was.
    let s = served("mcp_supervision_no_clarify");
    let result = call_modern(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2 }),
        json!({ "elicitation": { "form": {} } }),
        None,
    );
    assert!(result.get("inputRequests").is_none(), "{result}");
    assert_eq!(result["isError"], json!(true), "{result}");
}

#[test]
fn a_client_that_cannot_ask_is_answered_as_before() {
    let s = served("mcp_supervision_no_elicit");
    let sale = json!({ "id": 2, "price": 420 });
    // A modern client without form mode — no capability, or URL mode only —
    // and a legacy one: the call waits at once, and nobody is asked.
    for capabilities in [json!({}), json!({ "elicitation": { "url": {} } })] {
        let answered = call_modern(
            &s,
            "clerk",
            "alice",
            "sell_pet_tool",
            sale.clone(),
            capabilities,
            None,
        );
        assert_eq!(answered["resultType"], json!("complete"), "{answered}");
        waiting(&answered);
    }
    waiting(&call_tool(&s, "clerk", "alice", "sell_pet_tool", sale));
    assert_eq!(reasons(&s), vec![None], "one request, no reason");
    // An answer nobody asked for is ignored, as the revision says.
    let answered = call_modern(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 1, "price": 500 }),
        json!({}),
        Some(json!({ "approval": { "action": "accept", "content": { "reason": "unasked" } } })),
    );
    waiting(&answered);
    assert_eq!(reasons(&s), vec![None, None]);

    // A call that waits already is not asked about again, from a client that
    // could ask: its answer is the request that waits.
    let again = call_modern(
        &s,
        "clerk",
        "alice",
        "sell_pet_tool",
        json!({ "id": 2, "price": 420 }),
        json!({ "elicitation": { "form": {} } }),
        None,
    );
    assert_eq!(again["resultType"], json!("complete"), "{again}");
    waiting(&again);
    assert_eq!(reasons(&s), vec![None, None], "no new request, no reason");
}
