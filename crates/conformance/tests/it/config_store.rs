//! A deployment's configuration kept in its own database (ADR platform/010,
//! spec 022 phase 1): the `donat_config` store, the first release created by
//! the deploy-time `donat config init`, and serving from the current release.

use donat_conformance::{Running, Suite};

fn migrated(name: &str) -> Running {
    Suite::new(name).with_migrations().start()
}

fn db(suite: &Running) -> postgres::Client {
    postgres::Client::connect(suite.db_url(), postgres::NoTls)
        .expect("connect to the suite database")
}

#[test]
fn the_store_has_releases_their_documents_and_one_current_pointer() {
    let suite = migrated("config_store_tables");
    let mut db = db(&suite);
    let row = db
        .query_one(
            "SELECT to_regclass('donat_config.release') IS NOT NULL,
                    to_regclass('donat_config.release_document') IS NOT NULL,
                    to_regclass('donat_config.current') IS NOT NULL,
                    to_regclass('donat_config.journal') IS NOT NULL",
            &[],
        )
        .expect("read the catalog");
    assert!(
        row.get::<_, bool>(0)
            && row.get::<_, bool>(1)
            && row.get::<_, bool>(2)
            && row.get::<_, bool>(3)
    );

    // There is one current release, ever: the pointer is a singleton row.
    let error = db
        .execute(
            "INSERT INTO donat_config.release (digest, created_by) VALUES ('sha256:x', 'test');
             ",
            &[],
        )
        .and_then(|_| {
            db.execute(
                "INSERT INTO donat_config.current (singleton, release) VALUES (false, 1)",
                &[],
            )
        })
        .expect_err("a second pointer is refused");
    assert_eq!(
        error.code(),
        Some(&postgres::error::SqlState::CHECK_VIOLATION),
        "{error}"
    );

    // A document's path has one spelling and never leaves the configuration:
    // the same rule the engine's writer applies.
    for path in ["version.yaml", "a/b.yaml", ".hidden"] {
        db.execute(
            "INSERT INTO donat_config.release_document (release, path, content) VALUES (1, $1, '')",
            &[&path],
        )
        .unwrap_or_else(|error| panic!("{path}: {error}"));
    }
    for path in [
        "",
        "/a",
        "a/",
        "a//b",
        "./a",
        "a/./b",
        "a/.",
        "..",
        "a/../b",
        "x.yaml/.",
        "../escape.yaml",
    ] {
        let error = db
            .execute(
                "INSERT INTO donat_config.release_document (release, path, content) VALUES (1, $1, '')",
                &[&path],
            )
            .expect_err(path);
        assert_eq!(
            error.code(),
            Some(&postgres::error::SqlState::CHECK_VIOLATION),
            "{path}: {error}"
        );
    }
}

/// `donat config <args>` against the suite's database: what it printed, or
/// what it complained about.
fn donat_config(suite: &Running, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new(donat_conformance::engine_binary())
        .arg("config")
        .args(args)
        .env("DONAT_DATABASE_URL", suite.db_url())
        .output()
        .expect("running donat config");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!("{stdout}{stderr}"))
    }
}

#[test]
fn init_creates_the_first_release_naming_its_editor_once() {
    let suite = migrated("config_store_init");
    let first = donat_config(&suite, &["init", "--editor", "owner"]).expect("init");
    assert!(first.contains("release 1 is current (created)"), "{first}");

    // Run again — a stand that runs it on every start — it changes nothing.
    let again = donat_config(&suite, &["init", "--editor", "owner"]).expect("init again");
    assert!(
        again.contains("release 1 is current (already current)"),
        "{again}"
    );

    let mut db = db(&suite);
    let count: i64 = db
        .query_one("SELECT count(*) FROM donat_config.release", &[])
        .unwrap()
        .get(0);
    assert_eq!(count, 1);
    let paths: Vec<String> = db
        .query(
            "SELECT path FROM donat_config.release_document WHERE release = 1 ORDER BY path",
            &[],
        )
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        paths,
        [
            "configuration.yaml",
            "databases/databases.yaml",
            "databases/default/tables/tables.yaml",
            "permissions.yaml",
            "version.yaml",
        ]
    );
    let journal: Vec<(String, String)> = db
        .query(
            "SELECT actor, action FROM donat_config.journal ORDER BY id",
            &[],
        )
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(journal, [("deploy".to_string(), "initialized".to_string())]);

    let shown = donat_config(&suite, &["show"]).expect("show");
    assert!(shown.contains("release 1"), "{shown}");
    assert!(shown.contains("editors: owner"), "{shown}");
    assert!(shown.contains("sha256:"), "{shown}");
}

#[test]
fn init_refuses_an_editor_that_is_not_a_role_name() {
    let suite = migrated("config_store_init_refused");
    let error = donat_config(&suite, &["init", "--editor", "Owner; drop"]).expect_err("refused");
    assert!(error.contains("not a role name"), "{error}");
    let count: i64 = db(&suite)
        .query_one("SELECT count(*) FROM donat_config.release", &[])
        .unwrap()
        .get(0);
    assert_eq!(count, 0);
}

#[test]
fn show_says_there_is_nothing_yet_and_what_to_run() {
    let suite = migrated("config_store_show_empty");
    let error = donat_config(&suite, &["show"]).expect_err("no release yet");
    assert!(
        error.contains("no current release: run `donat config init --editor <role>` first"),
        "{error}"
    );
}

fn repository() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const PETSHOP_ENV: &[(&str, &str)] = &[
    ("PETSHOP_PAYMENT_BASE_URL", "http://127.0.0.1:9"),
    ("PETSHOP_PAYMENT_API_TOKEN", "petshop-test-payment"),
    ("PETSHOP_TAX_BASE_URL", "http://127.0.0.1:9"),
    ("PETSHOP_TAX_API_TOKEN", "petshop-test-tax"),
    ("DONAT_MOCK_CARRIER_BASE_URL", "http://127.0.0.1:9"),
    ("DONAT_MOCK_CARRIER_TOKEN", "petshop-test-carrier"),
    ("PETSHOP_NOTIFICATION_BASE_URL", "http://127.0.0.1:9"),
    (
        "PETSHOP_NOTIFICATION_API_TOKEN",
        "petshop-test-notification",
    ),
    ("PETSHOP_PAYOUT_BASE_URL", "http://127.0.0.1:9"),
    ("PETSHOP_PAYOUT_API_TOKEN", "petshop-test-payout"),
    ("PETSHOP_FILE_SIGNING_SECRET", "petshop-test-file-signing"),
    ("PETSHOP_S3_KEY", "petshop-test-key"),
    ("PETSHOP_S3_SECRET", "petshop-test-secret"),
    ("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous"),
];

/// The test's own setup, not a product path (importing a directory is phase
/// 7): every file under `dir` stored as the current release.
fn store_directory_as_current_release(suite: &Running, dir: &std::path::Path) {
    fn walk(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.push((relative, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let mut documents = Vec::new();
    walk(dir, dir, &mut documents);
    let mut db = db(suite);
    let mut tx = db.transaction().unwrap();
    tx.execute(
        "INSERT INTO donat_config.release (digest, created_by, state) VALUES ('sha256:test', 'test', 'applied')",
        &[],
    )
    .unwrap();
    for (path, content) in &documents {
        tx.execute(
            "INSERT INTO donat_config.release_document (release, path, content) VALUES (1, $1, $2)",
            &[path, content],
        )
        .unwrap();
    }
    tx.execute("INSERT INTO donat_config.current (release) VALUES (1)", &[])
        .unwrap();
    tx.commit().unwrap();
}

fn donat(suite: &Running, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    std::process::Command::new(donat_conformance::engine_binary())
        .args(args)
        .env("DONAT_DATABASE_URL", suite.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", suite.db_url())
        .env_remove("DONAT_METADATA_DIR")
        .env_remove("DONAT_CONFIG_SOURCE")
        .envs(env.iter().copied())
        .output()
        .expect("running donat")
}

fn said(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn petshop_loads_the_same_from_its_directory_and_from_its_release() {
    let suite = migrated("config_store_petshop_same");
    let petshop = repository().join("examples/petshop/metadata");
    store_directory_as_current_release(&suite, &petshop);
    let out = std::env::temp_dir().join(format!("donat-config-same-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let from_dir = out.join("from-dir.json");
    let from_db = out.join("from-db.json");

    let dir_run = donat(
        &suite,
        &[
            "--metadata-dir",
            petshop.to_str().unwrap(),
            "dump-core-config",
            "--out",
            from_dir.to_str().unwrap(),
        ],
        PETSHOP_ENV,
    );
    assert!(dir_run.status.success(), "{}", said(&dir_run));
    let db_run = donat(
        &suite,
        &[
            "--config-source",
            "database",
            "dump-core-config",
            "--out",
            from_db.to_str().unwrap(),
        ],
        PETSHOP_ENV,
    );
    assert!(db_run.status.success(), "{}", said(&db_run));
    assert_eq!(
        std::fs::read_to_string(&from_dir).unwrap(),
        std::fs::read_to_string(&from_db).unwrap(),
        "the release loads as the directory it was made from"
    );
    // The helper stored a made-up digest: what is served is named by the
    // digest of what was read, and the difference is said.
    assert!(
        said(&db_run).contains("does not match the digest stored with it"),
        "{}",
        said(&db_run)
    );
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn a_first_release_validates_and_serves_from_the_database() {
    let suite = migrated("config_store_serve");
    donat_config(&suite, &["init", "--editor", "owner"]).expect("init");
    let unauthorized = [("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")];

    let validated = donat(
        &suite,
        &["--config-source", "database", "validate"],
        &unauthorized,
    );
    assert!(validated.status.success(), "{}", said(&validated));

    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut child = std::process::Command::new(donat_conformance::engine_binary())
        .args(["--port", &port.to_string(), "--config-source", "database"])
        .env("DONAT_DATABASE_URL", suite.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", suite.db_url())
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
        .env("DONAT_LOG_FORMAT", "text")
        .env_remove("DONAT_METADATA_DIR")
        .env_remove("DONAT_CONFIG_SOURCE")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("serving from the database");

    // Wait on the engine saying it listens — an event, not the clock — with
    // every log line kept for the failure message.
    let (lines, heard) = std::sync::mpsc::channel::<String>();
    for stream in [
        Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>,
        Box::new(child.stderr.take().unwrap()),
    ] {
        let lines = lines.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stream)
                .lines()
                .map_while(Result::ok)
            {
                if lines.send(line).is_err() {
                    break;
                }
            }
        });
    }
    drop(lines);
    let mut log = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let listening = loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match heard.recv_timeout(left) {
            Ok(line) => {
                let listens = line.contains("listening");
                log.push(line);
                if listens {
                    break true;
                }
            }
            Err(_) => break false,
        }
    };
    let health = listening
        .then(|| reqwest::blocking::get(format!("http://127.0.0.1:{port}/healthz")).ok())
        .flatten()
        .map(|response| response.status().is_success());
    child.kill().ok();
    child.wait().ok();
    let log = log.join("\n");
    assert!(listening, "the engine never said it listens:\n{log}");
    assert_eq!(health, Some(true), "{log}");
    assert!(log.contains("serving release 1"), "{log}");
}

#[test]
fn serving_from_the_database_without_a_release_says_what_to_run() {
    let suite = migrated("config_store_serve_empty");
    let output = donat(&suite, &["--config-source", "database", "validate"], &[]);
    assert!(!output.status.success());
    assert!(
        said(&output).contains("no current release: run `donat config init --editor <role>` first"),
        "{}",
        said(&output)
    );
}

#[test]
fn a_directory_and_the_database_together_are_refused() {
    let suite = migrated("config_store_both_sources");
    donat_config(&suite, &["init", "--editor", "owner"]).expect("init");
    let output = donat(
        &suite,
        &[
            "--config-source",
            "database",
            "--metadata-dir",
            "/tmp",
            "validate",
        ],
        &[],
    );
    assert!(!output.status.success());
    assert!(
        said(&output).contains("do not also give a metadata directory"),
        "{}",
        said(&output)
    );
}

#[test]
fn migrate_from_the_database_deploys_the_release_processes() {
    let suite = migrated("config_store_migrate");
    let petshop = repository().join("examples/petshop");
    let schema = donat(
        &suite,
        &[
            "migrate",
            "--migrations-dir",
            petshop.join("migrations").to_str().unwrap(),
        ],
        PETSHOP_ENV,
    );
    assert!(schema.status.success(), "{}", said(&schema));
    store_directory_as_current_release(&suite, &petshop.join("metadata"));

    let deployed = donat(
        &suite,
        &[
            "--config-source",
            "database",
            "migrate",
            "--migrations-dir",
            petshop.join("migrations").to_str().unwrap(),
            "--source",
            "default",
        ],
        PETSHOP_ENV,
    );
    assert!(deployed.status.success(), "{}", said(&deployed));
    let active: i64 = db(&suite)
        .query_one(
            "SELECT count(*) FROM donat.process_definition_versions WHERE status = 'active'",
            &[],
        )
        .unwrap()
        .get(0);
    assert!(
        active > 0,
        "petshop's processes are deployed from the release"
    );
}

#[test]
fn init_never_changes_the_editor_of_a_release_that_is_current() {
    let suite = migrated("config_store_init_other_editor");
    donat_config(&suite, &["init", "--editor", "owner"]).expect("init");
    let error = donat_config(&suite, &["init", "--editor", "manager"]).expect_err("refused");
    assert!(
        error.contains("its editors are [owner], not `manager`"),
        "{error}"
    );
    let shown = donat_config(&suite, &["show"]).expect("show");
    assert!(shown.contains("editors: owner"), "{shown}");
}

#[test]
fn a_command_that_reads_a_directory_refuses_the_database_source() {
    let suite = migrated("config_store_other_command");
    donat_config(&suite, &["init", "--editor", "owner"]).expect("init");
    let output = donat(
        &suite,
        &[
            "--config-source",
            "database",
            "codegen",
            "go",
            "--out",
            "/tmp/x",
        ],
        &[],
    );
    assert!(!output.status.success());
    assert!(
        said(&output).contains(
            "--config-source database is read by serve, validate, migrate and dump-core-config"
        ),
        "{}",
        said(&output)
    );
    // `config` itself never needs the source.
    let shown = donat(
        &suite,
        &["--config-source", "database", "config", "show"],
        &[],
    );
    assert!(shown.status.success(), "{}", said(&shown));
}

#[test]
fn a_release_in_the_database_composes_nothing_outside_itself() {
    let suite = migrated("config_store_extends");
    let dir = std::env::temp_dir().join(format!("donat-config-extends-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(dir.join("extends.yaml"), "extends:\n  - path: /etc\n").unwrap();
    store_directory_as_current_release(&suite, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    let output = donat(&suite, &["--config-source", "database", "validate"], &[]);
    assert!(!output.status.success());
    assert!(
        said(&output).contains("release 1 has extends.yaml"),
        "{}",
        said(&output)
    );
}

#[test]
fn with_the_database_source_set_everywhere_migrate_and_auth_still_run_before_a_release() {
    let suite = migrated("config_store_env_everywhere");
    let everywhere = [("DONAT_CONFIG_SOURCE", "database")];
    // No release yet: migrate applies the schema alone and says what is next.
    let migrated = donat(
        &suite,
        &[
            "migrate",
            "--migrations-dir",
            repository().join("migrations").to_str().unwrap(),
        ],
        &everywhere,
    );
    assert!(migrated.status.success(), "{}", said(&migrated));
    assert!(
        said(&migrated).contains("run `donat config init` next"),
        "{}",
        said(&migrated)
    );
    // The first person is made whatever the source: auth reads no metadata.
    let person = donat(
        &suite,
        &[
            "auth",
            "user",
            "--email",
            "owner@example.com",
            "--role",
            "owner",
        ],
        &everywhere,
    );
    assert!(person.status.success(), "{}", said(&person));
    let first = donat(
        &suite,
        &["config", "init", "--editor", "owner"],
        &everywhere,
    );
    assert!(first.status.success(), "{}", said(&first));
}

#[test]
fn init_writes_a_release_only_to_the_database_its_source_names() {
    let suite = migrated("config_store_init_elsewhere");
    let output = std::process::Command::new(donat_conformance::engine_binary())
        .args([
            "--database-url",
            suite.db_url(),
            "config",
            "init",
            "--editor",
            "owner",
        ])
        .env_remove("DONAT_DATABASE_URL")
        .env_remove("DONAT_CONFIG_SOURCE")
        .output()
        .expect("running donat config init");
    assert!(!output.status.success(), "{}", said(&output));
    assert!(
        said(&output).contains("set DONAT_DATABASE_URL to the database the release is written to"),
        "{}",
        said(&output)
    );
    let count: i64 = db(&suite)
        .query_one("SELECT count(*) FROM donat_config.release", &[])
        .unwrap()
        .get(0);
    assert_eq!(count, 0);
}

#[test]
fn export_writes_the_current_release_as_a_metadata_directory() {
    let suite = migrated("config_store_export");
    donat_config(&suite, &["init", "--editor", "owner"]).expect("init");
    let out = std::env::temp_dir().join(format!("donat-config-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let exported =
        donat_config(&suite, &["export", "--out", out.to_str().unwrap()]).expect("export");
    assert!(exported.contains("release 1 written"), "{exported}");
    assert!(
        std::fs::read_to_string(out.join("configuration.yaml"))
            .unwrap()
            .contains("editors: [owner]")
    );
    let validated = donat(
        &suite,
        &["--metadata-dir", out.to_str().unwrap(), "validate"],
        &[("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")],
    );
    assert!(
        validated.status.success(),
        "the export is a metadata directory: {}",
        said(&validated)
    );
    // Never over files that are there.
    let again = donat_config(&suite, &["export", "--out", out.to_str().unwrap()]).unwrap_err();
    assert!(again.contains("is not empty"), "{again}");
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn import_makes_a_directory_the_first_release_naming_its_editor() {
    let suite = migrated("config_store_import_first");
    let petshop = repository().join("examples/petshop/metadata");
    let refused = donat_config(
        &suite,
        &["import", "--metadata-dir", petshop.to_str().unwrap()],
    )
    .unwrap_err();
    assert!(refused.contains("names no editor"), "{refused}");

    let said = donat_config(
        &suite,
        &[
            "import",
            "--metadata-dir",
            petshop.to_str().unwrap(),
            "--editor",
            "owner",
        ],
    )
    .expect("import");
    assert!(said.contains("release 1 is current"), "{said}");
    let shown = donat_config(&suite, &["show"]).expect("show");
    assert!(shown.contains("editors: owner"), "{shown}");
    let stored: i64 = db(&suite)
        .query_one(
            "SELECT count(*) FROM donat_config.release_document WHERE release = 1",
            &[],
        )
        .unwrap()
        .get(0);
    let files = walk_count(&petshop);
    assert_eq!(
        stored as usize,
        files + 1,
        "every file, and configuration.yaml"
    );
}

fn walk_count(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| !path.file_name().unwrap().to_string_lossy().starts_with('.'))
        .map(|path| if path.is_dir() { walk_count(&path) } else { 1 })
        .sum()
}

#[test]
fn import_into_a_deployment_with_a_release_replaces_the_draft_only() {
    let suite = migrated("config_store_import_draft");
    donat_config(&suite, &["init", "--editor", "owner"]).expect("init");
    let dir = std::env::temp_dir().join(format!("donat-config-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("databases/default/tables")).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(dir.join("configuration.yaml"), "editors:\n- owner\n").unwrap();
    std::fs::write(
        dir.join("databases/databases.yaml"),
        "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables: \"!include default/tables/tables.yaml\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("databases/default/tables/tables.yaml"), "[]\n").unwrap();

    // A deploy that seeds on every upgrade: with a release current it
    // changes nothing, the draft included.
    let draft_before: i64 = db(&suite)
        .query_one("SELECT count(*) FROM donat_config.draft_document", &[])
        .unwrap()
        .get(0);
    let said = donat_config(
        &suite,
        &[
            "import",
            "--first-only",
            "--metadata-dir",
            dir.to_str().unwrap(),
        ],
    )
    .expect("import --first-only");
    assert!(said.contains("nothing was brought in"), "{said}");
    let draft_after: i64 = db(&suite)
        .query_one("SELECT count(*) FROM donat_config.draft_document", &[])
        .unwrap()
        .get(0);
    assert_eq!(draft_before, draft_after);

    let said =
        donat_config(&suite, &["import", "--metadata-dir", dir.to_str().unwrap()]).expect("import");
    assert!(said.contains("the draft is now"), "{said}");
    let draft: Vec<String> = db(&suite)
        .query(
            "SELECT path FROM donat_config.draft_document ORDER BY path",
            &[],
        )
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        draft,
        [
            "configuration.yaml",
            "databases/databases.yaml",
            "databases/default/tables/tables.yaml",
            "version.yaml"
        ]
    );
    let current: i64 = db(&suite)
        .query_one("SELECT release FROM donat_config.current", &[])
        .unwrap()
        .get(0);
    assert_eq!(
        current, 1,
        "what is served is unchanged until an editor publishes"
    );
    let deleted: i64 = db(&suite)
        .query_one(
            "SELECT count(*) FROM donat_config.journal WHERE action = 'draft_deleted' AND path = 'permissions.yaml'",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(deleted, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_refuses_what_the_configuration_could_not_keep_before_storing_anything() {
    let suite = migrated("config_store_import_refused");
    let dir = std::env::temp_dir().join(format!("donat-config-import-big-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(dir.join("configuration.yaml"), "editors: [owner]\n").unwrap();
    std::fs::write(
        dir.join("notes.yaml"),
        format!("# {}\n", "x".repeat(70_000)),
    )
    .unwrap();
    let big =
        donat_config(&suite, &["import", "--metadata-dir", dir.to_str().unwrap()]).unwrap_err();
    assert!(big.contains("a document is at most"), "{big}");

    // What is stored is what loads: a hidden file the loader would include
    // is not imported, so the directory is refused rather than stored broken.
    std::fs::remove_file(dir.join("notes.yaml")).unwrap();
    std::fs::write(dir.join("actions.yaml"), "\"!include .hidden.yaml\"\n").unwrap();
    std::fs::write(dir.join(".hidden.yaml"), "[]\n").unwrap();
    let hidden =
        donat_config(&suite, &["import", "--metadata-dir", dir.to_str().unwrap()]).unwrap_err();
    assert!(hidden.contains("does not load"), "{hidden}");
    let releases: i64 = db(&suite)
        .query_one("SELECT count(*) FROM donat_config.release", &[])
        .unwrap()
        .get(0);
    assert_eq!(releases, 0, "nothing was stored");
    let _ = std::fs::remove_dir_all(&dir);
}
