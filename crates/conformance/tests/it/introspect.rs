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
        company.batch_execute(COMPANY_SCHEMA).unwrap();
        company
            .batch_execute(&format!(
                "INSERT INTO customer (name, email) VALUES ('{ROW_VALUE}', '{ROW_VALUE}@x');
                 ANALYZE;"
            ))
            .unwrap();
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
    Command::new(engine_binary())
        .args(["introspect", "--metadata-dir"])
        .arg(dir)
        .args(["--source", "crm"])
        .args(extra)
        .env("APP_CRM_DATABASE_URL", &company.url)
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
