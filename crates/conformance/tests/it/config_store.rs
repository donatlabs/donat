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

    // A document's path never leaves the configuration.
    for path in ["../escape.yaml", "/etc/passwd", "a/../b.yaml"] {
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
