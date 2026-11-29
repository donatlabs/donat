//! Conformance for declared metrics — `cubes.yaml` beside the metadata and
//! `metrics:` in `mcp.yaml`.
//!
//! These are Donat-owned cases, in two halves. The first is deploy time: each
//! case is a small metadata directory and the sentence `donat validate` — or
//! the engine at boot — refuses it with. A cube either deploys with every role it lists able to
//! aggregate its table and to select every column it reaches, or the
//! deployment does not start. There is no aggregate-only form of a column a
//! role cannot select: grouping by it, a group of one row, or a threshold
//! filter on it each hand the value back.
//!
//! The second half is the tools that serve a cube, called over `/mcp` as a
//! role against the deployment `fixtures/mcp/metrics/setup.yaml` builds. The
//! fixtures hold the exact structured results; the tests here hold what a
//! fixture cannot — the harness drops `result.content` before it compares, so
//! every refusal's message, and the text a client without `structuredContent`
//! gives its model, are asserted in Rust.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use donat_conformance::{Running, Suite, Transport, engine_binary, fixture_root, pg_admin_url};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

/// Where the metric fixtures live, under the fixture root.
const METRICS: &str = "mcp/metrics";

/// The tables of `fixtures/mcp/metrics/setup.yaml`, without their rows:
/// `validate` and a refused boot read no data.
const TABLES: &str = "
CREATE TABLE region (
  id INT PRIMARY KEY,
  name TEXT NOT NULL,
  code TEXT NOT NULL
);
CREATE TABLE sale (
  id INT PRIMARY KEY,
  customer_id TEXT NOT NULL,
  region_id INT REFERENCES region,
  status TEXT NOT NULL,
  amount NUMERIC(10,2) NOT NULL,
  quantity INT NOT NULL,
  sold_at TIMESTAMPTZ NOT NULL,
  sold_on DATE NOT NULL
);
";

/// `manager` reads every sale and region and may aggregate; `customer` reads
/// their own sales, may aggregate them, and reads a region's id and name;
/// `analyst` reads three columns of every sale and may not aggregate; `user`
/// reads regions only.
const DATABASES: &str = "\
- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: DONAT_DATABASE_URL
  tables:
    - table: { schema: public, name: region }
      select_permissions:
        - role: manager
          permission: { columns: '*', filter: {}, allow_aggregations: true }
        - role: customer
          permission: { columns: [id, name], filter: {} }
        - role: user
          permission: { columns: '*', filter: {} }
    - table: { schema: public, name: sale }
      object_relationships:
        - name: region
          using:
            foreign_key_constraint_on: region_id
      select_permissions:
        - role: manager
          permission: { columns: '*', filter: {}, allow_aggregations: true }
        - role: customer
          permission:
            columns: '*'
            filter: { customer_id: { _eq: X-Donat-User-Id } }
            allow_aggregations: true
        - role: analyst
          permission: { columns: [id, status, amount], filter: {} }
";

/// `analyst` allowed to aggregate, so that what stops a cube for it is a
/// column it cannot select and not the missing flag.
fn analyst_may_aggregate() -> String {
    let old = "permission: { columns: [id, status, amount], filter: {} }";
    assert!(DATABASES.contains(old));
    DATABASES.replace(
        old,
        "permission: { columns: [id, status, amount], filter: {}, allow_aggregations: true }",
    )
}

const MCP: &str = "\
metrics:
  permissions: [manager, customer, analyst]
";

/// The cube every case starts from. It validates.
const CUBES: &str = "\
- name: sales
  description: Sales and what they earned.
  table: { schema: public, name: sale }
  measures:
    - { name: revenue, aggregate: sum, column: amount }
    - { name: units, aggregate: sum, column: quantity }
    - { name: sale_count, aggregate: count }
    - { name: customers, aggregate: count_distinct, column: customer_id }
    - { name: big_sales, aggregate: count, filter: { quantity: { _gt: 1 } } }
    - { name: average_sale, ratio: { numerator: revenue, denominator: sale_count } }
  dimensions:
    - { name: status, column: status }
    - { name: region, column: region.name }
  time_dimensions:
    - { name: sold_at, column: sold_at, time_zone: America/New_York }
    - { name: sold_at_utc, column: sold_at, time_zone: UTC }
    - { name: sold_on, column: sold_on }
  permissions:
    - { role: manager, rows: shared }
    - { role: customer, rows: own }
";

/// `CUBES` with one piece of text replaced, which must be there.
fn cubes_with(old: &str, new: &str) -> String {
    assert!(CUBES.contains(old), "the cube has no `{old}` to replace");
    CUBES.replacen(old, new, 1)
}

/// A cube of one measure, one more member and one role: small enough that the
/// one thing wrong with it is the only thing `validate` has to say.
fn small_cube(member: &str, role: &str, rows: &str) -> String {
    format!(
        "- name: sales\n  table: {{ schema: public, name: sale }}\n  measures:\n    - {{ name: revenue, aggregate: sum, column: amount }}\n{member}  permissions:\n    - {{ role: {role}, rows: {rows} }}\n"
    )
}

fn with_db(admin_url: &str, db: &str) -> String {
    let (prefix, _) = admin_url.rsplit_once('/').expect("PG_URL has a db path");
    format!("{prefix}/{db}")
}

/// A fresh database holding the two tables.
fn fresh_db(name: &str) -> String {
    let admin = pg_admin_url();
    let mut client = postgres::Client::connect(&admin, postgres::NoTls)
        .expect("connect to PG_URL (is postgres up?)");
    client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
        .expect("drop the metrics test database");
    client
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .expect("create the metrics test database");
    let url = with_db(&admin, name);
    postgres::Client::connect(&url, postgres::NoTls)
        .expect("connect to the metrics test database")
        .batch_execute(TABLES)
        .expect("create the tables");
    url
}

/// `validate` only reads, so every validate case shares one database.
fn validate_db() -> &'static str {
    static DB: OnceLock<String> = OnceLock::new();
    DB.get_or_init(|| fresh_db("conf_mcp_metrics_validate"))
}

/// A metadata directory holding the deployment with these declarations.
fn metadata_dir(databases: &str, cubes: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "dist_mcp_metrics_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for (rel, content) in [
        ("version.yaml", "version: 3\n"),
        ("databases/databases.yaml", databases),
        ("mcp.yaml", MCP),
        ("cubes.yaml", cubes),
    ] {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("create metadata directory");
        std::fs::write(path, content).expect("write metadata file");
    }
    dir
}

fn validate(metadata_dir: &Path) -> (bool, String) {
    let output = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(metadata_dir)
        .env("DONAT_DATABASE_URL", validate_db())
        .output()
        .expect("run donat validate");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

/// `donat validate` exits non-zero on the deployment and says `expected`.
#[track_caller]
fn assert_refused(databases: &str, cubes: &str, expected: &str) {
    let dir = metadata_dir(databases, cubes);
    let (ok, output) = validate(&dir);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    assert!(
        output.contains(expected),
        "validate must say:\n{expected}\nbut said:\n{output}"
    );
}

/// As [`assert_refused`], and the sentence is the only thing said about cubes.
#[track_caller]
fn assert_refused_only(databases: &str, cubes: &str, expected: &str) {
    let dir = metadata_dir(databases, cubes);
    let (ok, output) = validate(&dir);
    assert!(!ok, "the deployment unexpectedly validated:\n{output}");
    let said: Vec<&str> = output
        .lines()
        .filter(|line| line.contains("cube '"))
        .map(str::trim)
        .collect();
    assert_eq!(said.len(), 1, "one problem was expected:\n{output}");
    assert!(
        said[0].ends_with(expected),
        "validate must say:\n{expected}\nbut said:\n{output}"
    );
}

#[test]
fn validate_accepts_a_cube_every_listed_role_can_read() {
    let dir = metadata_dir(DATABASES, CUBES);
    let (ok, output) = validate(&dir);
    assert!(ok, "the deployment must validate:\n{output}");
}

#[test]
fn validate_refuses_a_dimension_on_a_hidden_column() {
    // Grouping by a column enumerates its values.
    assert_refused_only(
        &analyst_may_aggregate(),
        &small_cube(
            "  dimensions:\n    - { name: customer, column: customer_id }\n",
            "analyst",
            "shared",
        ),
        "cubes: cube 'sales' dimension 'customer': role 'analyst' cannot select public.sale.customer_id",
    );
    // A measure over one is no better: grouped down to one row it is the value.
    assert_refused_only(
        &analyst_may_aggregate(),
        &small_cube("", "analyst", "shared").replace(
            "{ name: revenue, aggregate: sum, column: amount }",
            "{ name: units, aggregate: sum, column: quantity }",
        ),
        "cubes: cube 'sales' measure 'units': role 'analyst' cannot select public.sale.quantity",
    );
    assert_refused_only(
        &analyst_may_aggregate(),
        &small_cube(
            "  time_dimensions:\n    - { name: sold_on, column: sold_on }\n",
            "analyst",
            "shared",
        ),
        "cubes: cube 'sales' time dimension 'sold_on': role 'analyst' cannot select public.sale.sold_on",
    );
}

#[test]
fn validate_refuses_a_measure_filter_on_a_hidden_column() {
    // A filter on a column counts the rows above a threshold in it.
    let cube = small_cube("", "analyst", "shared").replace(
        "{ name: revenue, aggregate: sum, column: amount }",
        "{ name: big_sales, aggregate: count, filter: { quantity: { _gt: 1 } } }",
    );
    assert_refused_only(
        &analyst_may_aggregate(),
        &cube,
        "cubes: cube 'sales' measure 'big_sales': role 'analyst' cannot select public.sale.quantity",
    );
}

#[test]
fn validate_refuses_a_hop_into_a_hidden_column() {
    // `customer` reads a region's id and name, not its code.
    assert_refused_only(
        DATABASES,
        &small_cube(
            "  dimensions:\n    - { name: region_code, column: region.code }\n",
            "customer",
            "own",
        ),
        "cubes: cube 'sales' dimension 'region_code': role 'customer' cannot select public.region.code",
    );
    // `analyst` reads no region at all.
    assert_refused_only(
        &analyst_may_aggregate(),
        &small_cube(
            "  dimensions:\n    - { name: region, column: region.name }\n",
            "analyst",
            "shared",
        ),
        "cubes: cube 'sales' dimension 'region': role 'analyst' has no select permission on public.region",
    );
}

#[test]
fn validate_refuses_a_role_without_aggregations() {
    assert_refused(
        DATABASES,
        &cubes_with(
            "    - { role: customer, rows: own }",
            "    - { role: customer, rows: own }\n    - { role: analyst, rows: shared }",
        ),
        "cube 'sales': role 'analyst' may not aggregate public.sale; its select permission needs allow_aggregations: true",
    );
}

#[test]
fn validate_refuses_rows_shared_on_a_caller_bound_permission() {
    assert_refused(
        DATABASES,
        &cubes_with(
            "{ role: customer, rows: own }",
            "{ role: customer, rows: shared }",
        ),
        "cube 'sales': role 'customer' declares rows: shared, but its select permission on public.sale bounds rows to the caller; declare rows: own",
    );
}

#[test]
fn validate_refuses_rows_own_on_an_unbound_permission() {
    assert_refused(
        DATABASES,
        &cubes_with(
            "{ role: manager, rows: shared }",
            "{ role: manager, rows: own }",
        ),
        "cube 'sales': role 'manager' declares rows: own, but its select permission on public.sale admits every caller's rows; declare rows: shared",
    );
}

#[test]
fn validate_refuses_a_timestamptz_without_time_zone() {
    assert_refused_only(
        DATABASES,
        &cubes_with(
            "{ name: sold_at_utc, column: sold_at, time_zone: UTC }",
            "{ name: sold_at_utc, column: sold_at }",
        ),
        "cubes: cube 'sales' time dimension 'sold_at_utc': a timestamptz column needs time_zone, the zone its days and months are counted in",
    );
}

#[test]
fn validate_refuses_a_zone_on_a_date_column() {
    assert_refused_only(
        DATABASES,
        &cubes_with(
            "{ name: sold_on, column: sold_on }",
            "{ name: sold_on, column: sold_on, time_zone: UTC }",
        ),
        "cubes: cube 'sales' time dimension 'sold_on': time_zone applies only to a timestamptz column; 'sold_on' is date",
    );
}

#[test]
fn validate_refuses_a_time_dimension_that_is_not_a_time() {
    assert_refused_only(
        DATABASES,
        &cubes_with(
            "{ name: sold_on, column: sold_on }",
            "{ name: sold_on, column: status }",
        ),
        "cubes: cube 'sales' time dimension 'sold_on': 'status' is text; a time dimension is a date, timestamp or timestamptz column",
    );
}

#[test]
fn validate_refuses_a_plain_dimension_on_a_timestamptz_column() {
    assert_refused_only(
        DATABASES,
        &cubes_with(
            "{ name: status, column: status }",
            "{ name: status, column: sold_at }",
        ),
        "cubes: cube 'sales' dimension 'status': 'sold_at' is timestamptz; declare it as a time dimension, with the time_zone its values are read in",
    );
}

#[test]
fn validate_refuses_sum_over_text() {
    assert_refused_only(
        DATABASES,
        &cubes_with(
            "{ name: revenue, aggregate: sum, column: amount }",
            "{ name: revenue, aggregate: sum, column: status }",
        ),
        "cubes: cube 'sales' measure 'revenue': sum needs a numeric column; 'status' is text",
    );
}

#[test]
fn validate_refuses_a_column_or_a_relationship_that_is_not_there() {
    assert_refused_only(
        DATABASES,
        &cubes_with(
            "{ name: status, column: status }",
            "{ name: status, column: state }",
        ),
        "cubes: cube 'sales' dimension 'status': public.sale has no column 'state'",
    );
    // The first relationship is checked at load; the second needs the catalog.
    assert_refused_only(
        DATABASES,
        &cubes_with(
            "{ name: region, column: region.name }",
            "{ name: region, column: region.country.name }",
        ),
        "cubes: cube 'sales' dimension 'region': 'country' is not an object relationship of public.region",
    );
    assert_refused_only(
        DATABASES,
        &cubes_with(
            "filter: { quantity: { _gt: 1 } }",
            "filter: { amount_paid: { _gt: 1 } }",
        ),
        "cubes: cube 'sales' measure 'big_sales': public.sale has no column 'amount_paid'",
    );
}

/// Whether the database `validate` runs against knows a time zone by name.
fn postgres_knows_zone(zone: &str) -> bool {
    let mut client = postgres::Client::connect(validate_db(), postgres::NoTls)
        .expect("connect to the metrics test database");
    client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1)",
            &[&zone],
        )
        .expect("ask the database for a zone")
        .get(0)
}

#[test]
fn validate_refuses_a_zone_postgres_does_not_know() {
    // The loader checks a zone against the names compiled into the engine and
    // the statement runs against the database's own copy, and the two can
    // differ. A zone added to the database's copy after its image was built is
    // the case; which side a given zone falls on is the database's to say, so
    // it is asked, and `validate` is held to its answer either way.
    let zone = "America/Coyhaique";
    let cubes = cubes_with("time_zone: UTC", &format!("time_zone: {zone}"));
    let dir = metadata_dir(DATABASES, &cubes);
    let (ok, output) = validate(&dir);
    if postgres_knows_zone(zone) {
        assert!(ok, "a zone the database knows must validate:\n{output}");
    } else {
        assert!(!ok, "the deployment unexpectedly validated:\n{output}");
        let expected = format!(
            "cubes: cube 'sales' time dimension 'sold_at_utc': time_zone '{zone}' is not known to this database"
        );
        assert!(output.contains(&expected), "{expected}\n---\n{output}");
    }
    // A zone both sides know is never refused.
    assert!(postgres_knows_zone("America/New_York"));
}

/// A port nothing is listening on at the moment it is returned.
fn unused_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind an ephemeral port")
        .local_addr()
        .expect("read the bound address")
        .port()
}

#[test]
fn engine_refuses_to_boot_with_an_unprovable_cube() {
    let db = fresh_db("conf_mcp_metrics_boot");
    let migrations = fixture_root().join("../../../migrations");
    let migrate = Command::new(engine_binary())
        .arg("migrate")
        .arg("--migrations-dir")
        .arg(&migrations)
        .env("DONAT_DATABASE_URL", &db)
        .output()
        .expect("run donat migrate");
    assert!(
        migrate.status.success(),
        "donat migrate failed:\n{}{}",
        String::from_utf8_lossy(&migrate.stdout),
        String::from_utf8_lossy(&migrate.stderr)
    );

    let dir = metadata_dir(
        DATABASES,
        &small_cube(
            "  dimensions:\n    - { name: region_code, column: region.code }\n",
            "customer",
            "own",
        ),
    );
    let log_path = dir.join("engine.log");
    let log = std::fs::File::create(&log_path).expect("create the engine log");
    let mut child = Command::new(engine_binary())
        .arg("--port")
        .arg(unused_port().to_string())
        .arg("--metadata-dir")
        .arg(&dir)
        .env("DONAT_DATABASE_URL", &db)
        .env("DONAT_GRAPHQL_DATABASE_URL", &db)
        // A boot that can resolve no session refuses before it reads a cube;
        // one explicit role for every request satisfies it.
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
        .stdout(Stdio::from(log.try_clone().expect("share the engine log")))
        .stderr(Stdio::from(log))
        .spawn()
        .expect("start donat");

    // The engine retries its first source sync before it gives up. The exit
    // is the event waited on; the deadline only bounds an engine that came up
    // and is serving the cube it could not prove.
    let pid = child.id();
    let (sent, exited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(child.wait());
    });
    let status = match exited.recv_timeout(Duration::from_secs(120)) {
        Ok(status) => status.expect("wait for the engine process"),
        Err(_) => {
            let _ = Command::new("kill").arg(pid.to_string()).status();
            panic!(
                "the engine is still running with a cube it cannot prove:\n{}",
                std::fs::read_to_string(&log_path).unwrap_or_default()
            );
        }
    };
    let output = std::fs::read_to_string(&log_path).expect("read the engine log");
    assert!(!status.success(), "the engine exited cleanly:\n{output}");
    let expected =
        "cube 'sales' dimension 'region_code': role 'customer' cannot select public.region.code";
    assert!(output.contains(expected), "{expected}\n---\n{output}");
}

/// The cubes of the served deployment, as the harness takes them.
fn served_cubes() -> serde_json::Value {
    json!([{
        "name": "sales",
        "description": "Sales and what they earned.",
        "table": { "schema": "{schema}", "name": "sale" },
        "measures": [
            { "name": "revenue", "aggregate": "sum", "column": "amount" },
            { "name": "units", "aggregate": "sum", "column": "quantity" },
            { "name": "sale_count", "aggregate": "count" },
            { "name": "customers", "aggregate": "count_distinct", "column": "customer_id" },
            { "name": "big_sales", "aggregate": "count", "filter": { "quantity": { "_gt": 1 } } },
            { "name": "average_sale", "ratio": { "numerator": "revenue", "denominator": "sale_count" } }
        ],
        "dimensions": [
            { "name": "status", "column": "status" },
            { "name": "region", "column": "region.name" }
        ],
        "time_dimensions": [
            { "name": "sold_at", "column": "sold_at", "time_zone": "America/New_York" },
            { "name": "sold_at_utc", "column": "sold_at", "time_zone": "UTC" },
            { "name": "sold_on", "column": "sold_on" }
        ],
        "permissions": [
            { "role": "manager", "rows": "shared" },
            { "role": "customer", "rows": "own" }
        ]
    }])
}

/// The deployment the metric fixtures run against, not yet started.
fn served(suite: &str) -> Running {
    let s = Suite::new(suite).start();
    s.setup_v1q(&format!("{METRICS}/setup.yaml"));
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(MCP).expect("mcp.yaml parses"));
    s.set_cubes(served_cubes());
    s
}

fn as_role(role: &str) -> Vec<(String, String)> {
    vec![("X-Donat-Role".to_string(), role.to_string())]
}

/// Call one tool as `role` and return the JSON-RPC `result`.
#[track_caller]
fn call(s: &Running, role: &str, tool: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments }
        }),
        &as_role(role),
    );
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

/// The message of a call that must be refused before anything runs: it
/// carries no structured result.
#[track_caller]
fn refusal(s: &Running, role: &str, tool: &str, arguments: Json) -> String {
    let result = call(s, role, tool, arguments);
    assert_eq!(result["isError"], json!(true), "{tool}: {result}");
    assert!(
        result.get("structuredContent").is_none(),
        "a refusal carries no structured result: {result}"
    );
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("a refusal carries its message as text: {result}"))
        .to_string()
}

#[test]
fn mcp_metric_tools() {
    let s = served("mcp_metrics");

    for fixture in [
        "initialize_instructions.yaml",
        "tools_list_manager.yaml",
        "tools_list_user_has_no_metric_tools.yaml",
        "list_cubes_manager.yaml",
        "list_cubes_analyst_empty.yaml",
        "describe_cube_manager.yaml",
        "describe_cube_customer.yaml",
        "describe_cube_forbidden_rejected.yaml",
        "describe_cube_unknown_rejected.yaml",
    ] {
        s.check_query_f(&format!("{METRICS}/{fixture}"), Transport::Http);
    }

    s.teardown_v1q(&format!("{METRICS}/teardown.yaml"));
}

#[test]
fn an_unknown_and_a_forbidden_cube_are_refused_alike() {
    let s = served("mcp_metrics_not_found");
    // `analyst` may call the tools and is listed by no cube; `ghost` is a
    // cube nothing declares. Each answer names what was asked for and nothing
    // that exists, so the two cannot be told apart.
    assert_eq!(
        refusal(&s, "analyst", "describe_cube", json!({ "name": "sales" })),
        "Cube 'sales' not found."
    );
    assert_eq!(
        refusal(&s, "manager", "describe_cube", json!({ "name": "ghost" })),
        "Cube 'ghost' not found."
    );
    // What is reflected is a name: anything else is refused by its shape,
    // before a cube is looked for.
    assert_eq!(
        refusal(
            &s,
            "manager",
            "describe_cube",
            json!({ "name": "sales' OR '1'='1" })
        ),
        "'name' must match [A-Za-z0-9_]{1,64}"
    );
    assert_eq!(
        refusal(&s, "manager", "describe_cube", json!({})),
        "missing required argument 'name'"
    );
    assert_eq!(
        refusal(&s, "manager", "describe_cube", json!({ "name": 7 })),
        "'name' must be a string"
    );
    for (tool, arguments) in [
        ("list_cubes", json!({ "name": "sales" })),
        ("describe_cube", json!({ "name": "sales", "verbose": true })),
    ] {
        assert_eq!(refusal(&s, "manager", tool, arguments), "unknown argument");
    }
    // A role `metrics.permissions` does not admit is told what a hidden
    // published tool says, before its arguments are read.
    for (tool, arguments) in [
        ("list_cubes", json!({})),
        ("describe_cube", json!({ "name": "sales" })),
        ("describe_cube", json!({ "nonsense": 1 })),
    ] {
        assert_eq!(
            refusal(&s, "user", tool, arguments),
            "tool is not available for this role"
        );
    }
}

#[test]
fn list_and_describe_text_is_the_json_of_the_result() {
    let s = served("mcp_metrics_text");
    let calls = [
        ("list_cubes", json!({})),
        ("describe_cube", json!({ "name": "sales" })),
    ];
    for role in ["manager", "customer"] {
        for (tool, arguments) in &calls {
            let result = call(&s, role, tool, arguments.clone());
            assert_eq!(
                result["isError"],
                json!(false),
                "{tool} as {role}: {result}"
            );
            let content = result["content"]
                .as_array()
                .unwrap_or_else(|| panic!("{tool} as {role} has content: {result}"));
            assert_eq!(content.len(), 1, "{tool} as {role}: {result}");
            assert_eq!(content[0]["type"], json!("text"), "{tool} as {role}");
            let text = content[0]["text"]
                .as_str()
                .unwrap_or_else(|| panic!("{tool} as {role} has text: {result}"));
            let parsed: Json = serde_json::from_str(text).unwrap_or_else(|error| {
                panic!("{tool} as {role}: text is not JSON ({error}): {text}")
            });
            assert!(parsed.is_object(), "{tool} as {role}: {text}");
            assert_eq!(
                parsed, result["structuredContent"],
                "{tool} as {role}: the text is the structured result"
            );
        }
    }
    // What a model without `structuredContent` reads names the cube.
    let result = call(&s, "manager", "list_cubes", json!({}));
    let text = result["content"][0]["text"].as_str().expect("text");
    assert!(text.contains("\"name\":\"sales\""), "{text}");
}

#[test]
fn metric_tools_are_absent_without_a_metrics_section() {
    // An `mcp.yaml` without `metrics:` publishes none of the three, and their
    // names are nobody's: a call is an unknown tool like any other, and
    // `initialize` says nothing about metrics.
    let s = Suite::new("mcp_metrics_absent").start();
    s.setup_v1q(&format!("{METRICS}/setup.yaml"));
    s.set_mcp_metadata(McpMetadata::default());
    for role in ["manager", "user"] {
        for tool in ["list_cubes", "describe_cube", "query_cube"] {
            assert_eq!(
                refusal(&s, role, tool, json!({})),
                "unknown tool",
                "{tool} as {role}"
            );
        }
    }
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "conformance", "version": "0" }
            }
        }),
        &[],
    );
    assert_eq!(status, 200, "{response}");
    assert!(
        response["result"].get("instructions").is_none(),
        "{response}"
    );
    s.teardown_v1q(&format!("{METRICS}/teardown.yaml"));
}
