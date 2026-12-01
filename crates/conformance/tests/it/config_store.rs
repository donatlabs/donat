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
