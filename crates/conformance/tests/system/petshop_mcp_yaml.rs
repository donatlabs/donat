//! The MCP Petshop example's own tests: `*_test.yaml` files beside the
//! metadata they exercise, run through `donat-testkit` — the runner behind
//! `donat test`. The example is what an agent is told before it calls a tool:
//! `knowledge/knowledge_test.yaml` asks the five context tools as each role,
//! and `mcp_test.yaml` stores a pair and asks who is handed it back. And it is
//! the numbers an agent may ask for: `cubes_test.yaml` asks the three metric
//! tools as each role.
//! One `#[test]` per file keeps cargo's filtering and parallelism; the last
//! test refuses a file nobody listed, so a new `_test.yaml` cannot silently go
//! unrun.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use donat_conformance::{engine_binary, pg_admin_url};
use donat_testkit::AppTestConfig;
use donat_testkit::runner::{self, RunConfig, TEST_FILE_SUFFIX};

fn petshop_mcp_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/petshop-mcp")
        .canonicalize()
        .expect("examples/petshop-mcp exists")
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn run(rel: &str) {
    let root = petshop_mcp_root();
    let app = AppTestConfig::load(&root).expect("examples/petshop-mcp/donat.test.yaml loads");
    let run = RunConfig {
        engine_binary: engine_binary(),
        engine_migrations_dir: workspace_root().join("migrations"),
        admin_database_url: pg_admin_url(),
        log_dir: workspace_root().join("target/app-test-logs"),
        filter: None,
        // Cargo already runs the files in parallel; within a file, two stands
        // at a time keeps the machine's share bounded.
        jobs: Some(2),
    };
    let file = app.metadata.join(rel);
    let report = runner::run_file(&app, &run, &file).expect("test file runs");
    let mut out = Vec::new();
    report.write(&mut out, &app.metadata).unwrap();
    let text = String::from_utf8_lossy(&out);
    eprintln!("{text}");
    assert!(!report.cases.is_empty(), "{rel} holds no test cases");
    assert_eq!(report.failed(), 0, "{rel} failed:\n{text}");
}

/// Every `_test.yaml` under the example's metadata, relative to it.
fn discovered() -> BTreeSet<String> {
    let app = AppTestConfig::load(&petshop_mcp_root()).unwrap();
    runner::discover(&app.metadata)
        .unwrap()
        .into_iter()
        .map(|p| {
            p.strip_prefix(&app.metadata)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

macro_rules! yaml_files {
    ($($name:ident => $rel:literal),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                run($rel);
            }
        )*

        const LISTED: &[&str] = &[$($rel),*];
    };
}

yaml_files! {
    cubes => "cubes_test.yaml",
    knowledge => "knowledge/knowledge_test.yaml",
    mcp => "mcp_test.yaml",
    public_order_item => "databases/default/tables/public_order_item_test.yaml",
    public_pet => "databases/default/tables/public_pet_test.yaml",
}

#[test]
fn every_test_file_has_a_cargo_entry() {
    let listed = LISTED
        .iter()
        .map(|s| s.to_string())
        .collect::<BTreeSet<_>>();
    let found = discovered();
    assert_eq!(
        found,
        listed,
        "every `{TEST_FILE_SUFFIX}` under examples/petshop-mcp/metadata must be listed in \
         `yaml_files!` here (found − listed = {:?}, listed − found = {:?})",
        found.difference(&listed).collect::<Vec<_>>(),
        listed.difference(&found).collect::<Vec<_>>()
    );
}
