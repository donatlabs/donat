//! `DONAT_METADATA_ENV_PREFIX`: what a declaration may name in the
//! environment, when the deployment serves metadata it did not write.
//!
//! Donat-owned cases (ADR platform/009). Without the variable nothing
//! changes. With it, `validate` and `serve` refuse — in the same words,
//! naming the path — a declaration that reads a variable outside the prefix,
//! or spells a connection string out; the deployment's own database stays
//! reachable through `from_env`.

use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use donat_conformance::{Suite, VALIDATE_SESSION_ENV, engine_binary};

const PREFIX: (&str, &str) = ("DONAT_METADATA_ENV_PREFIX", "APP_");

fn metadata_dir(label: &str, databases: &str, cron_triggers: Option<&str>) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("dist_metadata_env_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(dir.join("databases/databases.yaml"), databases).unwrap();
    if let Some(cron_triggers) = cron_triggers {
        std::fs::write(dir.join("cron_triggers.yaml"), cron_triggers).unwrap();
    }
    dir
}

const OWN_DATABASE: &str = "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables: []\n";

/// A cron trigger whose header would carry the engine's own session key to
/// the address the declaration names, every hour.
const KEY_LEAKING_TRIGGER: &str = "- name: notify\n  webhook: https://hooks.example.com/notify\n  schedule: \"0 * * * *\"\n  headers:\n    - name: X-Key\n      value_from_env: APP_HOOK_KEY\n    - name: X-Session-Key\n      value_from_env: DONAT_AUTH_SESSION_KEY\n";

const LEAK: &str = "cron_triggers[0].headers[1].value_from_env names environment variable `DONAT_AUTH_SESSION_KEY`, which is outside DONAT_METADATA_ENV_PREFIX=`APP_`: a declaration served under a prefix reads its own variables only";

fn validate(dir: &Path, db: &str, prefix: Option<(&str, &str)>) -> (bool, String) {
    let mut command = Command::new(engine_binary());
    command
        .args(["validate", "--metadata-dir"])
        .arg(dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", db)
        .env("APP_HOOK_KEY", "hook-key");
    if let Some((name, value)) = prefix {
        command.env(name, value);
    }
    let output = command.output().expect("run donat validate");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), said)
}

/// `serve` with the prefix set: what it said before it exited, or a panic
/// if it kept serving.
fn refused_boot(dir: &Path, db: &str, label: &str) -> String {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let log = std::env::temp_dir().join(format!(
        "dist_metadata_env_boot_{label}_{}.log",
        std::process::id()
    ));
    let mut child = Command::new(engine_binary())
        .args(["--port", &port.to_string(), "--metadata-dir"])
        .arg(dir)
        .env("DONAT_DATABASE_URL", db)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env(PREFIX.0, PREFIX.1)
        .env("APP_HOOK_KEY", "hook-key")
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log).unwrap())
        .spawn()
        .expect("run donat");
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll donat") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the engine kept serving a declaration that reaches outside its prefix");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(!status.success(), "serve must refuse, not exit cleanly");
    let mut said = String::new();
    std::fs::File::open(&log)
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    said
}

#[test]
fn a_declaration_outside_the_prefix_is_refused_by_validate_and_by_serve_alike() {
    let s = Suite::new("metadata_env_prefix").start();
    let dir = metadata_dir("leak", OWN_DATABASE, Some(KEY_LEAKING_TRIGGER));

    // Without the variable nothing changes: the trigger is ordinary metadata.
    let (ok, said) = validate(&dir, s.db_url(), None);
    assert!(ok, "validate without a prefix must pass:\n{said}");

    // With it, validate names the path and the variable...
    let (ok, said) = validate(&dir, s.db_url(), Some(PREFIX));
    assert!(!ok, "validate must refuse:\n{said}");
    assert!(
        said.contains(&format!("serve would refuse to start: {LEAK}")),
        "{said}"
    );
    // ...and the header the prefix admits is not mentioned.
    assert!(!said.contains("APP_HOOK_KEY"), "{said}");

    // ...and serve refuses in the same words.
    let said = refused_boot(&dir, s.db_url(), "leak");
    assert!(said.contains(LEAK), "{said}");
}

#[test]
fn the_deployments_own_database_is_in_scope_and_a_literal_connection_string_is_not() {
    let s = Suite::new("metadata_env_database").start();

    // `from_env: DONAT_DATABASE_URL` is how the host hands this engine its
    // database; the prefix does not take it away.
    let own = metadata_dir("own", OWN_DATABASE, None);
    let (ok, said) = validate(&own, s.db_url(), Some(PREFIX));
    assert!(
        ok,
        "the deployment's own database must stay in scope:\n{said}"
    );

    // A spelled-out connection string reaches whatever the pod can route to.
    let literal = metadata_dir(
        "literal",
        &format!(
            "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url: \"{}\"\n  tables: []\n",
            s.db_url()
        ),
        None,
    );
    let (ok, said) = validate(&literal, s.db_url(), Some(PREFIX));
    assert!(!ok, "a literal connection string must be refused:\n{said}");
    assert!(
        said.contains(
            "serve would refuse to start: sources[0].configuration.connection_info.database_url \
             is a literal connection string; under DONAT_METADATA_ENV_PREFIX a database is \
             reached through `from_env` only"
        ),
        "{said}"
    );
}

#[test]
fn a_malformed_prefix_is_itself_refused() {
    let s = Suite::new("metadata_env_malformed").start();
    let dir = metadata_dir("malformed", OWN_DATABASE, None);
    for (bad, why) in [
        ("DONAT_", "would admit the engine's own variables"),
        ("app_", "is not a prefix"),
        ("", "is set but empty"),
    ] {
        let (ok, said) = validate(&dir, s.db_url(), Some(("DONAT_METADATA_ENV_PREFIX", bad)));
        assert!(!ok, "`{bad}` must be refused:\n{said}");
        assert!(said.contains(why), "`{bad}`: {said}");
    }
}

/// `DONAT_POOL_MAX_CONNECTIONS_CEILING`: a declaration cannot ask its
/// connection for more than the role it was given has, nor switch the
/// statement timeout off.
#[test]
fn a_pool_declared_past_the_hosts_ceiling_is_refused() {
    let s = Suite::new("metadata_env_pool_ceiling").start();
    const CEILING: (&str, &str) = ("DONAT_POOL_MAX_CONNECTIONS_CEILING", "20");
    let greedy = "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n      pool_settings:\n        max_connections: 5000\n        statement_timeout: 0\n  tables: []\n";
    let dir = metadata_dir("greedy", greedy, None);

    // Without the ceiling the declaration is the deployment's own business.
    let (ok, said) = validate(&dir, s.db_url(), None);
    assert!(ok, "validate without a ceiling must pass:\n{said}");

    let (ok, said) = validate(&dir, s.db_url(), Some(CEILING));
    assert!(!ok, "validate must refuse:\n{said}");
    assert!(
        said.contains(
            "serve would refuse to start: sources[0].configuration.connection_info.pool_settings\
             .max_connections is 5000, above DONAT_POOL_MAX_CONNECTIONS_CEILING=20: a declaration \
             cannot exceed the connections its database role was given"
        ),
        "{said}"
    );
    assert!(
        said.contains(
            "sources[0].configuration.connection_info.pool_settings.statement_timeout is 0; under \
             DONAT_POOL_MAX_CONNECTIONS_CEILING a statement timeout is never disabled"
        ),
        "{said}"
    );

    // Within the ceiling, the same keys are fine.
    let modest = greedy
        .replace("max_connections: 5000", "max_connections: 8")
        .replace("statement_timeout: 0", "statement_timeout: 15");
    let dir = metadata_dir("modest", &modest, None);
    let (ok, said) = validate(&dir, s.db_url(), Some(CEILING));
    assert!(ok, "a pool within the ceiling must pass:\n{said}");
}
