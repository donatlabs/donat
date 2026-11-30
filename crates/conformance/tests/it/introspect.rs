//! `donat introspect`: a company's existing database, found rather than
//! retyped. A declared source's catalog becomes one tracking file per table,
//! with relationships from its foreign keys and no permissions; a second run
//! changes nothing; `--check` reports drift; no row is ever read.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use donat_conformance::{VALIDATE_SESSION_ENV, engine_binary, pg_admin_url};

/// A value only a row holds: it must appear in nothing introspect writes.
const ROW_VALUE: &str = "a-value-only-a-row-holds";

const COMPANY_SCHEMA: &str = r#"
CREATE TABLE customer (
  id bigserial PRIMARY KEY,
  name text NOT NULL,
  email text UNIQUE
);
COMMENT ON TABLE customer IS 'People who bought something';
COMMENT ON COLUMN customer.email IS 'Where receipts go';
CREATE TABLE "order" (
  id bigserial PRIMARY KEY,
  customer_id bigint NOT NULL REFERENCES customer(id),
  placed_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE product (
  sku text NOT NULL,
  region text NOT NULL,
  title text NOT NULL,
  PRIMARY KEY (sku, region)
);
CREATE TABLE order_line (
  id bigserial PRIMARY KEY,
  order_id bigint NOT NULL REFERENCES "order"(id),
  sku text NOT NULL,
  region text NOT NULL,
  FOREIGN KEY (sku, region) REFERENCES product(sku, region)
);
CREATE VIEW big_customer AS SELECT id, name FROM customer;
CREATE SCHEMA sales;
CREATE TABLE sales.target (id int PRIMARY KEY, amount numeric);
CREATE TABLE event (id bigint, at date NOT NULL) PARTITION BY RANGE (at);
CREATE TABLE event_2026 PARTITION OF event FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
"#;

struct Company {
    admin: String,
    name: String,
    url: String,
}

impl Company {
    fn new(label: &str) -> Self {
        let company = Self::with(label, COMPANY_SCHEMA);
        company.sql(&format!(
            "INSERT INTO customer (name, email) VALUES ('{ROW_VALUE}', '{ROW_VALUE}@x'); ANALYZE;"
        ));
        company
    }

    /// A database holding only `schema`.
    fn with(label: &str, schema: &str) -> Self {
        let admin = pg_admin_url();
        let name = format!("conf_introspect_{label}");
        let mut client = postgres::Client::connect(&admin, postgres::NoTls).expect("PG_URL");
        client
            .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
            .unwrap();
        client
            .batch_execute(&format!("CREATE DATABASE {name}"))
            .unwrap();
        let url = format!("{}/{name}", admin.rsplit_once('/').unwrap().0);
        let mut company = postgres::Client::connect(&url, postgres::NoTls).unwrap();
        company.batch_execute(schema).unwrap();
        Self { admin, name, url }
    }

    fn sql(&self, statement: &str) {
        let mut client = postgres::Client::connect(&self.url, postgres::NoTls).unwrap();
        client.batch_execute(statement).unwrap();
    }
}

impl Drop for Company {
    fn drop(&mut self) {
        if let Ok(mut client) = postgres::Client::connect(&self.admin, postgres::NoTls) {
            let _ = client.batch_execute(&format!(
                "DROP DATABASE IF EXISTS {} WITH (FORCE)",
                self.name
            ));
        }
    }
}

fn metadata(label: &str, tables: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("introspect_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("databases/crm/tables")).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(
        dir.join("databases/databases.yaml"),
        format!(
            "- name: crm\n  kind: postgres\n  configuration:\n    connection_info:\n      \
             database_url:\n        from_env: APP_CRM_DATABASE_URL\n  {tables}\n"
        ),
    )
    .unwrap();
    std::fs::write(dir.join("databases/crm/tables/tables.yaml"), "[]\n").unwrap();
    dir
}

fn introspect(company: &Company, dir: &Path, extra: &[&str]) -> Output {
    introspect_at(&company.url, dir, extra)
}

fn introspect_at(url: &str, dir: &Path, extra: &[&str]) -> Output {
    Command::new(engine_binary())
        .args(["introspect", "--metadata-dir"])
        .arg(dir)
        .args(["--source", "crm"])
        .args(extra)
        .env("APP_CRM_DATABASE_URL", url)
        .output()
        .expect("run donat introspect")
}

fn said(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn read(dir: &Path, path: &str) -> String {
    std::fs::read_to_string(dir.join(path)).unwrap_or_else(|_| panic!("{path} was not written"))
}

/// Every file under the metadata directory, with its content.
fn snapshot(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push((path.clone(), std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_company_database_becomes_tracking_files_with_relationships_and_no_permissions() {
    let company = Company::new("tracks");
    let dir = metadata("tracks", "tables: \"!include crm/tables/tables.yaml\"");
    let summary = dir.join("summary.json");

    let output = introspect(&company, &dir, &["--summary", summary.to_str().unwrap()]);
    assert!(output.status.success(), "{}", said(&output));
    assert!(
        said(&output).contains("with no permissions"),
        "{}",
        said(&output)
    );

    let tables = read(&dir, "databases/crm/tables/tables.yaml");
    for file in [
        "public_big_customer.yaml",
        "public_customer.yaml",
        "public_event.yaml",
        "public_order.yaml",
        "public_order_line.yaml",
        "public_product.yaml",
        "sales_target.yaml",
    ] {
        assert!(
            tables.contains(&format!("- \"!include {file}\"")),
            "{file} not included:\n{tables}"
        );
    }
    // A partition is its parent's: only the partitioned table is tracked.
    assert!(!tables.contains("event_2026"), "{tables}");

    let order = read(&dir, "databases/crm/tables/public_order.yaml");
    assert_eq!(
        order,
        "table:\n  name: order\n  schema: public\nobject_relationships:\n- name: customer\n  \
         using:\n    foreign_key_constraint_on: customer_id\narray_relationships:\n- name: \
         order_lines\n  using:\n    foreign_key_constraint_on:\n      column: order_id\n      \
         table:\n        name: order_line\n        schema: public\n"
    );
    let line = read(&dir, "databases/crm/tables/public_order_line.yaml");
    assert!(
        line.contains(
            "- name: product\n  using:\n    foreign_key_constraint_on:\n    - region\n    - sku\n"
        ),
        "{line}"
    );

    let everything = snapshot(&dir);
    for (path, content) in &everything {
        assert!(
            !content.contains("permissions"),
            "{} grants something:\n{content}",
            path.display()
        );
        assert!(
            !content.contains(ROW_VALUE),
            "{} carries a row's value:\n{content}",
            path.display()
        );
    }

    let summary: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&summary).unwrap()).unwrap();
    let customer = summary["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|table| table["name"] == "customer")
        .unwrap();
    assert_eq!(customer["comment"], "People who bought something");
    assert_eq!(customer["estimated_rows"], 1);
    assert_eq!(customer["tracked_before"], false);
    let email = customer["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|column| column["name"] == "email")
        .unwrap();
    assert_eq!(email["comment"], "Where receipts go");
    assert_eq!(email["type"], "text");

    // What it wrote loads and holds against the database it read.
    let validated = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(&dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("APP_CRM_DATABASE_URL", &company.url)
        .output()
        .expect("run donat validate");
    assert!(validated.status.success(), "{}", said(&validated));

    // A second run writes nothing and changes nothing.
    let again = introspect(&company, &dir, &[]);
    assert!(again.status.success(), "{}", said(&again));
    assert!(said(&again).contains("nothing written"), "{}", said(&again));
    assert_eq!(snapshot(&dir), everything);
}

#[test]
fn check_writes_nothing_and_names_the_tables_either_side_lacks() {
    let company = Company::new("check");
    let dir = metadata("check", "tables: \"!include crm/tables/tables.yaml\"");
    assert!(introspect(&company, &dir, &[]).status.success());

    let clean = introspect(&company, &dir, &["--check"]);
    assert!(clean.status.success(), "{}", said(&clean));

    company.sql("CREATE TABLE refund (id int PRIMARY KEY); DROP TABLE sales.target;");
    let before = snapshot(&dir);
    let drift = introspect(&company, &dir, &["--check"]);
    assert!(!drift.status.success(), "{}", said(&drift));
    let text = said(&drift);
    assert!(text.contains("untracked: public.refund"), "{text}");
    assert!(text.contains("missing: sales.target"), "{text}");
    assert_eq!(snapshot(&dir), before, "--check wrote something");

    // Without --check only the new table is written; the existing files stay.
    let added = introspect(&company, &dir, &[]);
    assert!(added.status.success(), "{}", said(&added));
    assert!(read(&dir, "databases/crm/tables/public_refund.yaml").contains("name: refund"));
    assert!(
        said(&added).contains("missing: sales.target"),
        "{}",
        said(&added)
    );
    for (path, content) in before {
        if path.ends_with("tables.yaml") {
            continue;
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            content,
            "{} was rewritten",
            path.display()
        );
    }
    let tables = read(&dir, "databases/crm/tables/tables.yaml");
    assert!(
        tables.ends_with("- \"!include public_refund.yaml\"\n"),
        "{tables}"
    );
}

#[test]
fn a_source_with_nowhere_to_write_is_refused_with_what_to_write() {
    let company = Company::new("refusals");

    let inline = metadata("inline", "tables: []");
    let output = introspect(&company, &inline, &[]);
    assert!(!output.status.success());
    assert!(
        said(&output).contains(
            "lists its tables inline; introspect writes one file per table, so replace the list \
             with `tables: \"!include crm/tables/tables.yaml\"`"
        ),
        "{}",
        said(&output)
    );

    let unnamed = metadata("unnamed", "");
    let output = introspect(&company, &unnamed, &[]);
    assert!(!output.status.success());
    assert!(
        said(&output)
            .contains("names no tables file; add `tables: \"!include crm/tables/tables.yaml\"`"),
        "{}",
        said(&output)
    );

    let unknown = metadata("unknown", "tables: \"!include crm/tables/tables.yaml\"");
    let output = Command::new(engine_binary())
        .args(["introspect", "--metadata-dir"])
        .arg(&unknown)
        .args(["--source", "billing"])
        .env("APP_CRM_DATABASE_URL", &company.url)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        said(&output).contains("source `billing` was not found in metadata"),
        "{}",
        said(&output)
    );
}

fn validate(company: &Company, dir: &Path) -> Output {
    Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("APP_CRM_DATABASE_URL", &company.url)
        .output()
        .expect("run donat validate")
}

fn tracking_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join("databases/crm/tables"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "tables.yaml")
        .collect();
    names.sort();
    names
}

#[test]
fn names_a_file_or_a_schema_cannot_hold_still_give_a_loadable_metadata_directory() {
    let company = Company::with(
        "odd",
        r#"
        CREATE TABLE "say""hi" (id int PRIMARY KEY);
        CREATE TABLE "back\slash" (id int PRIMARY KEY);
        CREATE TABLE "b/c" (id int PRIMARY KEY);
        CREATE TABLE "my-table" (id int PRIMARY KEY, "unit price" numeric, unit_price numeric);
        CREATE TABLE "2024_sales" (id int PRIMARY KEY);
        CREATE SCHEMA a; CREATE SCHEMA a_b;
        CREATE TABLE a.b_c (id int PRIMARY KEY);
        CREATE TABLE a_b.c (id int PRIMARY KEY);
        "#,
    );
    let dir = metadata("odd", "tables: \"!include crm/tables/tables.yaml\"");
    let output = introspect(&company, &dir, &[]);
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(
        tracking_files(&dir),
        vec![
            "a_b_c.yaml",
            "a_b_c_2.yaml",
            "public_2024_sales.yaml",
            "public_b_c.yaml",
            "public_back_slash.yaml",
            "public_my_table.yaml",
            "public_say_hi.yaml",
        ]
    );
    let my_table = read(&dir, "databases/crm/tables/public_my_table.yaml");
    assert!(my_table.contains("custom_name: my_table"), "{my_table}");
    assert!(my_table.contains("unit price: unit_price_2"), "{my_table}");
    let validated = validate(&company, &dir);
    assert!(validated.status.success(), "{}", said(&validated));
    let again = introspect(&company, &dir, &[]);
    assert!(said(&again).contains("nothing written"), "{}", said(&again));
}

#[test]
fn a_tables_list_in_any_shape_gains_its_lines_and_still_loads() {
    let company = Company::with("shapes", "CREATE TABLE refund (id int PRIMARY KEY);");
    for (label, text) in [
        ("comment", "[] # nothing yet\n"),
        ("heading", "# the company's tables\n[]\n"),
        ("flow", "[\"!include kept.yaml\"]\n"),
        ("block", "# kept\n- \"!include kept.yaml\"\n"),
        ("missing", ""),
    ] {
        let dir = metadata(
            &format!("shape_{label}"),
            "tables: \"!include crm/tables/tables.yaml\"",
        );
        let tables = dir.join("databases/crm/tables/tables.yaml");
        if text.is_empty() {
            std::fs::remove_file(&tables).unwrap();
        } else {
            std::fs::write(&tables, text).unwrap();
        }
        if text.contains("kept.yaml") {
            company.sql("CREATE TABLE IF NOT EXISTS kept (id int PRIMARY KEY);");
            std::fs::write(
                dir.join("databases/crm/tables/kept.yaml"),
                "table:\n  name: kept\n  schema: public\n",
            )
            .unwrap();
        }
        let output = introspect(&company, &dir, &[]);
        assert!(output.status.success(), "{label}: {}", said(&output));
        let after = std::fs::read_to_string(&tables).unwrap();
        assert!(
            after.contains("!include public_refund.yaml"),
            "{label}: {after}"
        );
        if label == "block" {
            assert!(
                after.starts_with("# kept\n"),
                "a block list keeps its text: {after}"
            );
        }
        let validated = validate(&company, &dir);
        assert!(validated.status.success(), "{label}: {}", said(&validated));
        company.sql("DROP TABLE IF EXISTS kept;");
    }
}

#[test]
fn a_key_is_read_as_declared_not_as_the_copies_postgres_keeps_on_partitions() {
    let company = Company::with(
        "keys",
        r#"
        CREATE TABLE event (id int, at date, title text, PRIMARY KEY (id, at)) PARTITION BY RANGE (at);
        CREATE TABLE event_2026 PARTITION OF event FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
        CREATE TABLE event_2027 PARTITION OF event FOR VALUES FROM ('2027-01-01') TO ('2028-01-01');
        CREATE TABLE attendee (
          id int PRIMARY KEY, event_id int, event_at date,
          CONSTRAINT z_evt FOREIGN KEY (event_id, event_at) REFERENCES event (id, at)
        );
        CREATE TABLE a (id int PRIMARY KEY);
        CREATE TABLE b (id int PRIMARY KEY);
        CREATE TABLE c (id int PRIMARY KEY, x_id int REFERENCES a (id), CONSTRAINT c_b FOREIGN KEY (x_id) REFERENCES b (id));
        "#,
    );
    let dir = metadata("keys", "tables: \"!include crm/tables/tables.yaml\"");
    let summary = dir.join("summary.json");
    let output = introspect(&company, &dir, &["--summary", summary.to_str().unwrap()]);
    assert!(output.status.success(), "{}", said(&output));
    let summary: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&summary).unwrap()).unwrap();
    let attendee = summary["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|table| table["name"] == "attendee")
        .unwrap();
    assert_eq!(
        attendee["foreign_keys"],
        serde_json::json!([{
            "columns": ["event_at", "event_id"],
            "references": "public.event",
            "referenced_columns": ["at", "id"]
        }])
    );
    let attendee = read(&dir, "databases/crm/tables/public_attendee.yaml");
    assert!(attendee.contains("- name: event\n"), "{attendee}");
    let c = read(&dir, "databases/crm/tables/public_c.yaml");
    for target in ["a", "b"] {
        assert!(
            c.contains(&format!(
                "- name: {target}\n  using:\n    manual_configuration:\n      remote_table:\n        name: {target}\n"
            )),
            "{c}"
        );
    }
    let validated = validate(&company, &dir);
    assert!(validated.status.success(), "{}", said(&validated));
}

#[test]
fn what_the_engine_or_an_extension_created_is_not_the_companys() {
    let company = Company::with(
        "owned",
        "CREATE EXTENSION IF NOT EXISTS postgis;
         CREATE TABLE refinery_schema_history (version int PRIMARY KEY);
         CREATE TABLE parcel (id int PRIMARY KEY);",
    );
    let dir = metadata("owned", "tables: \"!include crm/tables/tables.yaml\"");
    let output = introspect(&company, &dir, &[]);
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(tracking_files(&dir), vec!["public_parcel.yaml"]);
    let check = introspect(&company, &dir, &["--check"]);
    assert!(check.status.success(), "{}", said(&check));
}

#[test]
fn it_reads_with_a_role_that_may_read_no_row() {
    let company = Company::new("shape_only");
    company.sql(
        "DROP ROLE IF EXISTS introspect_shape_only;
         CREATE ROLE introspect_shape_only LOGIN PASSWORD 'shape-only';
         GRANT USAGE ON SCHEMA public, sales TO introspect_shape_only;
         REVOKE ALL ON ALL TABLES IN SCHEMA public, sales FROM introspect_shape_only;",
    );
    let url = company
        .url
        .replacen("postgres:postgres@", "introspect_shape_only:shape-only@", 1);
    assert_ne!(url, company.url, "the URL names the role");
    let dir = metadata("shape_only", "tables: \"!include crm/tables/tables.yaml\"");
    let summary = dir.join("summary.json");
    let output = introspect_at(&url, &dir, &["--summary", summary.to_str().unwrap()]);
    let text = said(&output);
    company.sql("DROP OWNED BY introspect_shape_only; DROP ROLE introspect_shape_only;");
    assert!(output.status.success(), "{text}");
    assert!(read(&dir, "databases/crm/tables/public_customer.yaml").contains("name: customer"));
}

#[test]
fn a_tenanted_source_is_told_which_tables_lack_the_key_and_nothing_is_written() {
    let company = Company::with(
        "tenanted",
        "CREATE TABLE store (id text PRIMARY KEY, status text NOT NULL);
         CREATE TABLE note (id int PRIMARY KEY, body text);
         CREATE TABLE sale (id int PRIMARY KEY, tenant_id text NOT NULL);",
    );
    let dir = metadata("tenanted", "tables: \"!include crm/tables/tables.yaml\"");
    // The registry is tracked already: tenancy.yaml names it.
    std::fs::write(
        dir.join("databases/crm/tables/public_store.yaml"),
        "table:\n  name: store\n  schema: public\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("databases/crm/tables/tables.yaml"),
        "- \"!include public_store.yaml\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("tenancy.yaml"),
        "source: crm\nbinding: row_key\nvariable: X-Donat-Tenant-Id\ntrust: jwt_claim\n\
         key: tenant_id\nregistry:\n  table: { schema: public, name: store }\n  key: id\n  \
         status:\n    column: status\n    serving: [active]\nkeys:\n  - { table: { schema: public, \
         name: store }, key: id }\n",
    )
    .unwrap();
    let output = introspect(&company, &dir, &[]);
    assert!(!output.status.success(), "{}", said(&output));
    let text = said(&output);
    assert!(text.contains("public.note (no `tenant_id`)"), "{text}");
    assert!(!text.contains("public.sale"), "{text}");
    assert!(text.contains("Nothing was written"), "{text}");
    assert_eq!(tracking_files(&dir), vec!["public_store.yaml"]);
    assert_eq!(
        read(&dir, "databases/crm/tables/tables.yaml"),
        "- \"!include public_store.yaml\"\n"
    );
}

#[test]
fn a_tables_file_outside_the_metadata_directory_and_a_check_with_a_summary_are_refused() {
    let company = Company::with("bounds", "CREATE TABLE parcel (id int PRIMARY KEY);");
    let outside = metadata(
        "outside",
        "tables: \"!include ../../elsewhere/tables.yaml\"",
    );
    let output = introspect(&company, &outside, &[]);
    assert!(!output.status.success());
    assert!(
        said(&output).contains("is not inside the metadata directory"),
        "{}",
        said(&output)
    );

    let dir = metadata(
        "check_summary",
        "tables: \"!include crm/tables/tables.yaml\"",
    );
    let output = introspect(&company, &dir, &["--check", "--summary", "/tmp/never.json"]);
    assert!(!output.status.success());
    assert!(said(&output).contains("--check writes nothing, so it takes no --summary"));
}
