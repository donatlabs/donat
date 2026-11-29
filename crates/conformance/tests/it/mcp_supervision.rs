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

use donat_conformance::{engine_binary, fixture_root, pg_admin_url};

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

/// Every engine migration but the one that creates `donat.approval_request`:
/// a database that was migrated before the table existed.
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
            if name.ends_with("__donat_approval_request.sql") {
                left_out += 1;
                continue;
            }
            std::fs::copy(&path, dir.join(name)).expect("copy a migration");
        }
        assert_eq!(left_out, 1, "one migration creates donat.approval_request");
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
