//! The support-notes example (`examples/support-notes`): free-text personal
//! data in a note is redacted by Presidio, called by declared connectors in a
//! process, and an agent reads only the redacted copy. Each `*_test.yaml` is
//! one cargo test, as `petshop_yaml` runs the petshop's.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use donat_conformance::{engine_binary, pg_admin_url};
use donat_testkit::AppTestConfig;
use donat_testkit::runner::{self, RunConfig, TEST_FILE_SUFFIX};

fn app_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/support-notes")
        .canonicalize()
        .expect("examples/support-notes exists")
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn run(rel: &str) {
    let root = app_root();
    let app = AppTestConfig::load(&root).expect("examples/support-notes/donat.test.yaml loads");
    let run = RunConfig {
        engine_binary: engine_binary(),
        engine_migrations_dir: workspace_root().join("migrations"),
        admin_database_url: pg_admin_url(),
        log_dir: workspace_root().join("target/app-test-logs"),
        filter: None,
        // Cargo already runs one test binary per file in parallel; within a
        // file, two stands at a time keeps the machine's share bounded.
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
    let app = AppTestConfig::load(&app_root()).unwrap();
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
    public_support_ticket => "databases/default/tables/public_support_ticket_test.yaml",
    note_redaction => "flows/note-redaction_test.yaml",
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
        "every `{TEST_FILE_SUFFIX}` under examples/support-notes/metadata must be listed in \
         `yaml_files!` here (found − listed = {:?}, listed − found = {:?})",
        found.difference(&listed).collect::<Vec<_>>(),
        listed.difference(&found).collect::<Vec<_>>()
    );
}
