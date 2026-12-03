//! Integration tests for the deploy-time subcommands `donat migrate`
//! (refinery DDL) and `donat validate` (metadata consistency). These are
//! the replacement for the runtime run_sql / metadata-mutation API: schema
//! is migrated out-of-band, metadata is validated against the migrated DB.

use std::path::{Path, PathBuf};
use std::process::Command;

use donat_conformance::{
    VALIDATE_SESSION_ENV, apply_sql_migration_dir, engine_binary, pg_admin_url,
};

fn with_db(admin_url: &str, db: &str) -> String {
    let (prefix, _) = admin_url.rsplit_once('/').expect("PG_URL has a db path");
    format!("{prefix}/{db}")
}

fn fresh_db(name: &str) -> String {
    let admin = pg_admin_url();
    let mut client = postgres::Client::connect(&admin, postgres::NoTls)
        .expect("connect to PG_URL (is postgres up?)");
    client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
        .unwrap();
    client
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .unwrap();
    with_db(&admin, name)
}

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dist_migrate_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// Run a donat subcommand; returns (success, combined output).
fn run(db_url: &str, args: &[&str]) -> (bool, String) {
    run_with_env(db_url, args, &[])
}

fn run_with_env(db_url: &str, args: &[&str], envs: &[(&str, &str)]) -> (bool, String) {
    let out = Command::new(engine_binary())
        .args(args)
        .env("DONAT_DATABASE_URL", db_url)
        .envs(envs.iter().copied())
        .output()
        .expect("spawn donat");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.success(), s)
}

/// The harness applies an example's own SQL outside refinery, and it has to
/// order those files numerically. A plain lexical sort runs `V10` before `V2`.
///
/// This needs a database, so it belongs beside the other migrator cases rather
/// than in the crate's unit tests, which run on every backend in the matrix —
/// including the ones that start no Postgres at all.
#[test]
fn migration_files_are_applied_in_numeric_order() {
    let db = fresh_db("conf_migration_files_sorted");
    let dir = tmpdir("migration_files_sorted");
    write(
        &dir.join("V10__insert_marker.sql"),
        "INSERT INTO migration_order (version) VALUES (10);",
    );
    write(
        &dir.join("V2__create_marker.sql"),
        "CREATE TABLE migration_order (version integer NOT NULL);",
    );

    apply_sql_migration_dir(&db, &dir).expect("migrations apply in numeric order");

    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let row = client
        .query_one("SELECT version FROM migration_order", &[])
        .expect("the later migration ran after the one that created its table");
    assert_eq!(row.get::<_, i32>(0), 10);
}

#[test]
fn migrate_applies_sql_and_is_idempotent() {
    let db = fresh_db("conf_migrate_apply");
    let migrations = tmpdir("apply");
    write(
        &migrations.join("V1771800240000__create_widget.sql"),
        "CREATE TABLE widget (id serial primary key, name text not null);\n\
         INSERT INTO widget (name) VALUES ('a'), ('b');\n",
    );

    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", migrations.to_str().unwrap()],
    );
    assert!(ok, "first migrate failed:\n{out}");
    assert!(
        out.contains("applied migration"),
        "expected applied log:\n{out}"
    );

    // Idempotent: a second run applies nothing.
    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", migrations.to_str().unwrap()],
    );
    assert!(ok, "second migrate failed:\n{out}");
    assert!(
        out.contains("up to date"),
        "expected up-to-date log:\n{out}"
    );

    // The table exists with the seeded rows, and refinery tracked the version.
    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let n: i64 = client
        .query_one("SELECT count(*) FROM widget", &[])
        .unwrap()
        .get(0);
    assert_eq!(n, 2, "seeded rows");
    let v: i64 = client
        .query_one(
            "SELECT version FROM refinery_schema_history ORDER BY version DESC LIMIT 1",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(v, 1_771_800_240_000, "tracked migration version");
}

#[test]
fn migrate_preinstalls_pgcrypto_for_uuid_defaults() {
    let db = fresh_db("conf_migrate_pgcrypto");
    let migrations = tmpdir("pgcrypto");
    write(
        &migrations.join("V1__create_uuid_widget.sql"),
        "CREATE TABLE widget (id uuid primary key default gen_random_uuid());\n",
    );

    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", migrations.to_str().unwrap()],
    );
    assert!(ok, "pgcrypto migrate failed:\n{out}");

    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let ext: String = client
        .query_one(
            "SELECT extname FROM pg_extension WHERE extname = 'pgcrypto'",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(ext, "pgcrypto");
}

#[test]
fn migrate_accepts_hasura_directory_migrations() {
    let db = fresh_db("conf_migrate_hasura_dirs");
    let migrations = tmpdir("hasura_dirs");
    write(
        &migrations.join("1771800240000_create_widget/up.sql"),
        "CREATE TABLE widget (id serial primary key, name text not null);\n",
    );

    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", migrations.to_str().unwrap()],
    );
    assert!(ok, "directory migrate failed:\n{out}");
    assert!(
        out.contains("applied migration"),
        "expected applied log:\n{out}"
    );

    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let v: i64 = client
        .query_one(
            "SELECT version FROM refinery_schema_history ORDER BY version DESC LIMIT 1",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(v, 1_771_800_240_000, "tracked migration version");
}

#[test]
fn migrate_can_adopt_existing_schema_when_enabled() {
    let db = fresh_db("conf_migrate_adopt_existing");
    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    client
        .batch_execute("CREATE TABLE widget (id serial primary key);\n")
        .unwrap();

    let migrations = tmpdir("adopt");
    write(
        &migrations.join("V1__create_widget.sql"),
        "CREATE TABLE widget (id serial primary key);\n",
    );

    let (ok, out) = run_with_env(
        &db,
        &["migrate", "--migrations-dir", migrations.to_str().unwrap()],
        &[("DONAT_ADOPT_EXISTING_SCHEMA", "true")],
    );
    assert!(ok, "adopt migrate failed:\n{out}");
    assert!(
        out.contains("adopted existing database schema") || out.contains("up to date"),
        "expected adoption log:\n{out}"
    );

    let v: i64 = client
        .query_one(
            "SELECT version FROM refinery_schema_history ORDER BY version DESC LIMIT 1",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(v, 1);
}

/// A database migrated before the move to timestamp versions must not try to
/// apply the same migrations again under their new numbers.
#[test]
fn migrate_carries_a_sequential_history_onto_timestamp_versions() {
    let db = fresh_db("conf_migrate_renumber");
    let sequential = tmpdir("renumber_seq");
    write(
        &sequential.join("V1__create_widget.sql"),
        "CREATE TABLE widget (id serial primary key, name text not null);\n",
    );
    write(
        &sequential.join("V2__add_widget_note.sql"),
        "ALTER TABLE widget ADD COLUMN note text;\n",
    );
    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", sequential.to_str().unwrap()],
    );
    assert!(ok, "sequential migrate failed:\n{out}");

    // The same two migrations, renamed to timestamps. Re-applying either one
    // would fail on the existing table or column.
    let stamped = tmpdir("renumber_ts");
    write(
        &stamped.join("V20260613222215__create_widget.sql"),
        "CREATE TABLE widget (id serial primary key, name text not null);\n",
    );
    write(
        &stamped.join("V20260613222216__add_widget_note.sql"),
        "ALTER TABLE widget ADD COLUMN note text;\n",
    );
    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", stamped.to_str().unwrap()],
    );
    assert!(ok, "timestamp migrate failed:\n{out}");
    assert!(
        out.contains("up to date"),
        "the renamed migrations must count as already applied:\n{out}"
    );

    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let versions: Vec<i64> = client
        .query(
            "SELECT version FROM refinery_schema_history ORDER BY version",
            &[],
        )
        .unwrap()
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        versions,
        vec![20_260_613_222_215, 20_260_613_222_216],
        "history carries the timestamp versions, and carries them exactly once"
    );
}

/// The carry-over joins on the migration name, so a name that does not
/// identify one migration is left for the ordinary version check to report.
#[test]
fn migrate_leaves_an_ambiguous_rename_alone() {
    let db = fresh_db("conf_migrate_renumber_ambiguous");
    let sequential = tmpdir("ambiguous_seq");
    write(
        &sequential.join("V1__widget.sql"),
        "CREATE TABLE widget_one (id serial primary key);\n",
    );
    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", sequential.to_str().unwrap()],
    );
    assert!(ok, "sequential migrate failed:\n{out}");

    // Two timestamped migrations share the applied name, so which one the
    // history row means is unknowable.
    let stamped = tmpdir("ambiguous_ts");
    write(
        &stamped.join("V20260613222215__widget.sql"),
        "CREATE TABLE widget_one (id serial primary key);\n",
    );
    write(
        &stamped.join("V20260613222216__widget.sql"),
        "CREATE TABLE widget_two (id serial primary key);\n",
    );
    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", stamped.to_str().unwrap()],
    );
    assert!(!ok, "an ambiguous rename must not be guessed at:\n{out}");

    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let versions: Vec<i64> = client
        .query(
            "SELECT version FROM refinery_schema_history ORDER BY version",
            &[],
        )
        .unwrap()
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(versions, vec![1], "the history is left untouched");
}

#[test]
fn validate_passes_when_consistent_and_fails_when_not() {
    let db = fresh_db("conf_migrate_validate");
    let migrations = tmpdir("validate_mig");
    write(
        &migrations.join("V1__create_widget.sql"),
        "CREATE TABLE widget (id serial primary key, name text not null);\n",
    );
    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", migrations.to_str().unwrap()],
    );
    assert!(ok, "migrate failed:\n{out}");

    // Metadata tracking the migrated table -> consistent.
    let md = tmpdir("meta_ok");
    write(&md.join("version.yaml"), "version: 3\n");
    write(
        &md.join("databases/databases.yaml"),
        "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_GRAPHQL_DATABASE_URL\n  tables: \"!include default/tables/tables.yaml\"\n",
    );
    write(
        &md.join("databases/default/tables/tables.yaml"),
        "- \"!include public_widget.yaml\"\n",
    );
    let widget = "table:\n  name: widget\n  schema: public\nselect_permissions:\n  - role: user\n    permission:\n      columns: \"*\"\n      filter: {}\n";
    write(
        &md.join("databases/default/tables/public_widget.yaml"),
        widget,
    );

    let (ok, out) = run_with_env(
        &db,
        &["validate", "--metadata-dir", md.to_str().unwrap()],
        &[("DONAT_GRAPHQL_DATABASE_URL", &db), VALIDATE_SESSION_ENV],
    );
    assert!(ok, "validate should pass for consistent metadata:\n{out}");
    assert!(
        out.contains("consistent"),
        "expected consistent log:\n{out}"
    );

    // Metadata tracking a non-existent table -> inconsistent, non-zero exit.
    write(
        &md.join("databases/default/tables/public_widget.yaml"),
        "table:\n  name: ghost\n  schema: public\n",
    );
    let (ok, out) = run_with_env(
        &db,
        &["validate", "--metadata-dir", md.to_str().unwrap()],
        &[("DONAT_GRAPHQL_DATABASE_URL", &db), VALIDATE_SESSION_ENV],
    );
    assert!(!ok, "validate should fail for a missing table:\n{out}");
    assert!(
        out.contains("does not exist in the database"),
        "expected missing-table inconsistency:\n{out}"
    );
}

#[test]
fn migrate_with_metadata_rejects_invalid_command_before_event_reconciliation() {
    let db = fresh_db("conf_migrate_invalid_command_metadata");
    let migrations = tmpdir("invalid_command_metadata_migrations");
    write(
        &migrations.join("V1__create_command_validation_orders.sql"),
        "CREATE TABLE command_validation_orders (id bigint PRIMARY KEY);\n",
    );

    let metadata = tmpdir("invalid_command_metadata");
    write(&metadata.join("version.yaml"), "version: 3\n");
    write(
        &metadata.join("databases/databases.yaml"),
        "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables:\n    - table:\n        schema: public\n        name: command_validation_orders\n      select_permissions:\n        - role: customer\n          permission:\n            columns: \"*\"\n            filter: {}\n      insert_permissions:\n        - role: customer\n          permission:\n            columns: \"*\"\n            check: {}\n      event_triggers:\n        - name: blocked_command\n          definition:\n            insert:\n              columns: \"*\"\n          webhook: http://example.invalid/events\n",
    );
    write(
        &metadata.join("commands.yaml"),
        "- name: create_order\n  source: default\n  permissions:\n    - role: customer\n  steps:\n    - name: order\n      insert:\n        table:\n          schema: public\n          name: command_validation_orders\n        object:\n          id:\n            literal: \"9223372036854775808\"\n        returning: [id]\n  result:\n    order_id:\n      step: order\n      column: id\n",
    );

    let (ok, output) = run(
        &db,
        &[
            "migrate",
            "--migrations-dir",
            migrations.to_str().unwrap(),
            "--metadata-dir",
            metadata.to_str().unwrap(),
        ],
    );

    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let migrated_table: bool = client
        .query_one(
            "SELECT to_regclass('public.command_validation_orders') IS NOT NULL",
            &[],
        )
        .unwrap()
        .get(0);
    let reconciled_trigger_count: i64 = client
        .query_one(
            "SELECT count(*)\n             FROM pg_trigger trigger\n             JOIN pg_class relation ON relation.oid = trigger.tgrelid\n             JOIN pg_namespace namespace ON namespace.oid = relation.relnamespace\n             WHERE NOT trigger.tgisinternal\n               AND namespace.nspname = 'public'\n               AND relation.relname = 'command_validation_orders'\n               AND trigger.tgname = 'donat_notify_blocked_command_insert'",
            &[],
        )
        .unwrap()
        .get(0);

    assert!(
        !ok,
        "migrate --metadata-dir must reject the invalid command after DDL:\n{output}"
    );
    assert!(
        output.contains("commands[0].steps[0]") && output.contains("int8"),
        "migrate must report the command literal diagnostic:\n{output}"
    );
    assert!(
        migrated_table,
        "schema migration must complete before validation"
    );
    assert_eq!(
        reconciled_trigger_count, 0,
        "invalid metadata must not create event-trigger DDL during reconciliation"
    );
}

// ------------------------------------------------- the gate in front of serve

/// Variables that decide how a session is resolved. Whatever this machine has
/// set must not leak into a case that names exactly the ones it is about.
fn is_session_variable(name: &str) -> bool {
    name.starts_with("DONAT_AUTH_")
        || name.starts_with("DONAT_SSO_")
        || name.starts_with("DONAT_OIDC")
        || matches!(
            name,
            "DONAT_GRAPHQL_JWT_SECRET"
                | "DONAT_GRAPHQL_AUTH_HOOK"
                | "DONAT_GRAPHQL_AUTH_HOOK_MODE"
                | "DONAT_GRAPHQL_UNAUTHORIZED_ROLE"
        )
}

fn donat_with_sessions(db_url: &str, environment: &[(&str, &str)]) -> Command {
    let mut command = Command::new(engine_binary());
    for (name, _) in std::env::vars() {
        if is_session_variable(&name) || name == "DONAT_METADATA_DIR" {
            command.env_remove(name);
        }
    }
    command
        .env("DONAT_DATABASE_URL", db_url)
        .envs(environment.iter().copied());
    command
}

fn combined(output: &std::process::Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

/// `donat serve` with `environment`, which must refuse to start. Waits a
/// bounded time: an engine that started instead is killed and the case fails,
/// rather than the suite hanging on a server that is happily serving.
fn serve_refusal(db_url: &str, metadata_dir: &Path, environment: &[(&str, &str)]) -> String {
    let child = donat_with_sessions(db_url, environment)
        .args(["--metadata-dir", metadata_dir.to_str().unwrap()])
        .args(["serve", "--server-port", "0"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn donat serve");
    let pid = child.id();
    let (sent, exited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(child.wait_with_output());
    });
    let output = match exited.recv_timeout(std::time::Duration::from_secs(30)) {
        Ok(output) => output.expect("collect donat serve"),
        Err(_) => {
            let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
            panic!("serve started with {environment:?} instead of refusing");
        }
    };
    assert!(
        !output.status.success(),
        "serve exited cleanly with {environment:?}"
    );
    combined(&output)
}

/// A consistent database and metadata directory, so that whatever `validate`
/// refuses below is about the environment and nothing else.
fn consistent_widget_deployment(tag: &str) -> (String, PathBuf) {
    let db = fresh_db(&format!("conf_gate_{tag}"));
    let migrations = tmpdir(&format!("gate_{tag}_migrations"));
    write(
        &migrations.join("V1__create_widget.sql"),
        "CREATE TABLE widget (id serial primary key, name text not null);\n",
    );
    let (ok, out) = run(
        &db,
        &["migrate", "--migrations-dir", migrations.to_str().unwrap()],
    );
    assert!(ok, "migrate failed:\n{out}");
    let md = tmpdir(&format!("gate_{tag}_metadata"));
    write(&md.join("version.yaml"), "version: 3\n");
    write(
        &md.join("databases/databases.yaml"),
        "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables:\n    - table:\n        schema: public\n        name: widget\n      select_permissions:\n        - role: user\n          permission:\n            columns: \"*\"\n            filter: {}\n",
    );
    (db, md)
}

/// What a case is about, the environment it runs with, and the words both
/// commands must say.
type SessionCase<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);

const SESSION_KEY: &str = "conformance-session-signing-key-0123456789abcdef";
const PUBLIC_URL: &str = "https://app.example.com";

/// `validate` is the deploy gate in front of `serve`. Everything `serve`
/// refuses at start-up about how a session is resolved, `validate` refuses
/// too, in the same words — otherwise a deployment passes the gate, its new
/// replicas never become ready, and the old ones go on serving.
#[test]
fn validate_refuses_what_serve_refuses_about_sessions() {
    let (db, md) = consistent_widget_deployment("sessions");
    let shared_key = format!(r#"{{"type":"HS256","key":"{SESSION_KEY}"}}"#);
    let cases: Vec<SessionCase> = vec![
        (
            "no way to resolve a session",
            vec![],
            "no session can be resolved",
        ),
        (
            "a login setting without a session key",
            vec![
                ("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL),
                ("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous"),
            ],
            "DONAT_AUTH_PUBLIC_URL is set but the login is off",
        ),
        (
            "a single sign-on setting without a session key",
            vec![
                ("DONAT_SSO_DEFAULT_ROLE", "viewer"),
                ("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous"),
            ],
            "DONAT_SSO_DEFAULT_ROLE is set but the login is off",
        ),
        (
            "a session key too short to sign with",
            vec![
                ("DONAT_AUTH_SESSION_KEY", "too-short"),
                ("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL),
            ],
            "DONAT_AUTH_SESSION_KEY must be at least",
        ),
        (
            "an unusable JWT configuration",
            vec![("DONAT_GRAPHQL_JWT_SECRET", "not json")],
            "DONAT_GRAPHQL_JWT_SECRET is unusable",
        ),
        (
            "one key for the engine's sessions and an outside issuer's tokens",
            vec![
                ("DONAT_AUTH_SESSION_KEY", SESSION_KEY),
                ("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL),
                ("DONAT_GRAPHQL_JWT_SECRET", &shared_key),
            ],
            "two issuers and need two keys",
        ),
        (
            "a variable of the login that was removed",
            vec![
                ("DONAT_OIDC_CLIENT_ID", "panel"),
                ("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous"),
            ],
            "DONAT_OIDC_CLIENT_ID is set",
        ),
    ];
    for (what, environment, words) in cases {
        let output = donat_with_sessions(&db, &environment)
            .args(["validate", "--metadata-dir", md.to_str().unwrap()])
            .output()
            .expect("run donat validate");
        let gate = combined(&output);
        assert!(!output.status.success(), "validate passed {what}:\n{gate}");
        assert!(
            gate.contains(words),
            "validate on {what} did not say {words:?}:\n{gate}"
        );
        assert!(
            gate.contains("serve would refuse to start"),
            "validate on {what} does not say it is serve's refusal:\n{gate}"
        );
        assert!(
            !gate.contains("too-short"),
            "a key is never echoed:\n{gate}"
        );
        assert!(
            !gate.contains(SESSION_KEY),
            "a key is never echoed:\n{gate}"
        );

        let boot = serve_refusal(&db, &md, &environment);
        assert!(
            boot.contains(words),
            "serve on {what} did not say {words:?}:\n{boot}"
        );
    }
}

/// Each way in is enough on its own — the engine's own login included — and
/// a deployment served by a program that embeds the engine is not asked how
/// `serve` would resolve sessions, because that program hands it each one.
#[test]
fn validate_passes_any_one_way_to_resolve_a_session() {
    let (db, md) = consistent_widget_deployment("sessions_ok");
    for environment in [
        vec![VALIDATE_SESSION_ENV],
        vec![("DONAT_GRAPHQL_AUTH_HOOK", "http://hook.invalid/session")],
        vec![("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")],
        vec![
            ("DONAT_AUTH_SESSION_KEY", SESSION_KEY),
            ("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL),
        ],
    ] {
        let output = donat_with_sessions(&db, &environment)
            .args(["validate", "--metadata-dir", md.to_str().unwrap()])
            .output()
            .expect("run donat validate");
        assert!(
            output.status.success(),
            "validate refused {environment:?}:\n{}",
            combined(&output)
        );
    }

    let output = donat_with_sessions(&db, &[])
        .args([
            "validate",
            "--embedded",
            "--metadata-dir",
            md.to_str().unwrap(),
        ])
        .output()
        .expect("run donat validate --embedded");
    assert!(
        output.status.success(),
        "an embedded host resolves its own sessions:\n{}",
        combined(&output)
    );
}

// ------------------------------------------------------ a second source

fn two_source_metadata(tag: &str, billing_variable: &str) -> PathBuf {
    let md = tmpdir(tag);
    write(&md.join("version.yaml"), "version: 3\n");
    write(
        &md.join("databases/databases.yaml"),
        &format!(
            "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables: []\n- name: billing\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: {billing_variable}\n  tables:\n    - table:\n        schema: public\n        name: invoice\n      select_permissions:\n        - role: user\n          permission:\n            columns: \"*\"\n            filter: {{}}\n"
        ),
    );
    md
}

fn has_invoice_table(url: &str) -> bool {
    let mut client = postgres::Client::connect(url, postgres::NoTls).unwrap();
    client
        .query_one("SELECT to_regclass('public.invoice') IS NOT NULL", &[])
        .unwrap()
        .get(0)
}

/// A second Postgres source's schema is applied by `donat migrate`, to that
/// source's own database, resolved from its `connection_info` — not by hand.
/// `--schema-only` applies the SQL and nothing else, so it runs before the
/// source's tables exist for its metadata to be checked against.
#[test]
fn migrate_schema_only_applies_a_second_sources_schema_to_its_own_database() {
    let primary = fresh_db("conf_migrate_second_primary");
    let billing = fresh_db("conf_migrate_second_billing");
    let md = two_source_metadata("second_source_metadata", "BILLING_DATABASE_URL");
    let migrations = tmpdir("second_source_migrations");
    write(
        &migrations.join("V1__create_invoice.sql"),
        "CREATE TABLE invoice (id serial primary key, total numeric not null);\n",
    );
    let validate_billing = [
        "validate",
        "--metadata-dir",
        md.to_str().unwrap(),
        "--source",
        "billing",
    ];
    let migrate_billing = [
        "migrate",
        "--schema-only",
        "--metadata-dir",
        md.to_str().unwrap(),
        "--source",
        "billing",
        "--migrations-dir",
        migrations.to_str().unwrap(),
    ];

    let (ok, out) = run_with_env(
        &primary,
        &validate_billing,
        &[("BILLING_DATABASE_URL", &billing), VALIDATE_SESSION_ENV],
    );
    assert!(!ok, "the invoice table does not exist yet:\n{out}");

    let (ok, out) = run_with_env(
        &primary,
        &migrate_billing,
        &[("BILLING_DATABASE_URL", &billing)],
    );
    assert!(ok, "migrating the second source failed:\n{out}");
    assert!(out.contains("applied migration"), "{out}");
    assert!(
        has_invoice_table(&billing),
        "the schema went to the billing database"
    );
    assert!(
        !has_invoice_table(&primary),
        "and not to DONAT_DATABASE_URL"
    );

    let (ok, out) = run_with_env(
        &primary,
        &validate_billing,
        &[("BILLING_DATABASE_URL", &billing), VALIDATE_SESSION_ENV],
    );
    assert!(ok, "the second source validates once migrated:\n{out}");

    let (ok, out) = run_with_env(
        &primary,
        &migrate_billing,
        &[("BILLING_DATABASE_URL", &billing)],
    );
    assert!(ok && out.contains("up to date"), "{out}");
}

/// A source whose database variable is unset is refused by name. It is never
/// migrated into `DONAT_DATABASE_URL` instead, and a source the metadata does
/// not declare is not guessed at.
#[test]
fn migrate_schema_only_refuses_a_source_it_cannot_resolve() {
    let primary = fresh_db("conf_migrate_second_unresolved");
    let md = two_source_metadata(
        "second_source_unresolved_metadata",
        "CONF_UNSET_BILLING_DATABASE_URL",
    );
    let migrations = tmpdir("second_source_unresolved_migrations");
    write(
        &migrations.join("V1__create_invoice.sql"),
        "CREATE TABLE invoice (id serial primary key);\n",
    );
    for (source, words) in [
        ("billing", "CONF_UNSET_BILLING_DATABASE_URL"),
        ("ledger", "source `ledger` was not found in metadata"),
    ] {
        let (ok, out) = run(
            &primary,
            &[
                "migrate",
                "--schema-only",
                "--metadata-dir",
                md.to_str().unwrap(),
                "--source",
                source,
                "--migrations-dir",
                migrations.to_str().unwrap(),
            ],
        );
        assert!(!ok, "migrate --source {source} should refuse:\n{out}");
        assert!(out.contains(words), "{out}");
    }
    assert!(
        !has_invoice_table(&primary),
        "nothing reached DONAT_DATABASE_URL"
    );
}

/// The engine's migrations and an application's keep separate histories: an
/// application migration may carry the same version as one of the engine's,
/// in either order, and a database migrated before the histories were
/// separated is carried over. (A team's `V20261202120000__ws_create_workspace`
/// collided with the engine's `V20261202120000__donat_config_draft`, and the
/// upgrade stopped half applied.)
#[test]
fn an_application_migration_may_share_a_version_with_the_engines() {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let engine = engine.to_str().unwrap();
    let app = tmpdir("shares_engine_version");
    write(
        &app.join("V20261202120000__ws_create_workspace.sql"),
        "CREATE TABLE ws_workspace (id int PRIMARY KEY);",
    );
    let app = app.to_str().unwrap();
    let applied = |db: &str, table: &str| -> Vec<String> {
        let mut client = postgres::Client::connect(db, postgres::NoTls).unwrap();
        client
            .query(
                &format!("SELECT name FROM {table} WHERE version = 20261202120000"),
                &[],
            )
            .unwrap()
            .into_iter()
            .map(|row| row.get(0))
            .collect()
    };

    // Application first, then the engine; then the engine first.
    for (label, order) in [
        ("app_first", [app, engine]),
        ("engine_first", [engine, app]),
    ] {
        let db = fresh_db(&format!("conf_migrate_shared_version_{label}"));
        for dir in order {
            let (ok, out) = run(&db, &["migrate", "--migrations-dir", dir]);
            assert!(ok, "{label}: migrate {dir} failed:\n{out}");
        }
        assert_eq!(
            applied(&db, "refinery_schema_history"),
            ["ws_create_workspace"],
            "{label}"
        );
        assert_eq!(
            applied(&db, "donat.engine_migration_history"),
            ["donat_config_draft"],
            "{label}"
        );
        // Both again: nothing to do.
        for dir in order {
            let (ok, out) = run(&db, &["migrate", "--migrations-dir", dir]);
            assert!(
                ok && out.contains("up to date"),
                "{label}: second run of {dir}:\n{out}"
            );
        }
    }

    // A database migrated before the histories were separated: the engine's
    // rows sit in refinery_schema_history beside the application's. The
    // engine's are moved out, the application's stay, and the colliding
    // application migration then applies.
    let db = fresh_db("conf_migrate_shared_version_legacy");
    let (ok, out) = run(&db, &["migrate", "--migrations-dir", engine]);
    assert!(ok, "{out}");
    {
        let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
        client
            .batch_execute(
                "INSERT INTO refinery_schema_history (version, name, applied_on)
                   SELECT version, name, applied_on FROM donat.engine_migration_history
                   WHERE version < 20261202120000;
                 DELETE FROM donat.engine_migration_history WHERE version < 20261202120000;",
            )
            .unwrap();
    }
    let (ok, out) = run(&db, &["migrate", "--migrations-dir", app]);
    assert!(ok, "legacy, application: {out}");
    // The application's migration took its version; the engine's own rows
    // stay in the shared table too (an older image rolled back to still
    // reads its history there), and are in the engine's history as well.
    assert_eq!(
        applied(&db, "refinery_schema_history"),
        ["ws_create_workspace"]
    );
    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let (shared, copied): (i64, i64) = {
        let row = client
            .query_one(
                "SELECT (SELECT count(*) FROM refinery_schema_history WHERE version < 20261202120000),
                        (SELECT count(*) FROM donat.engine_migration_history WHERE version < 20261202120000)",
                &[],
            )
            .unwrap();
        (row.get(0), row.get(1))
    };
    assert!(
        shared > 0 && shared == copied,
        "shared {shared}, copied {copied}"
    );
    let (ok, out) = run(&db, &["migrate", "--migrations-dir", engine]);
    assert!(ok && out.contains("up to date"), "legacy, engine: {out}");
}

/// Every divergence is found before anything is applied, and a run that
/// fails part way keeps nothing; `--check` says what would happen and
/// changes nothing.
#[test]
fn a_run_is_checked_whole_and_applied_whole() {
    let db = fresh_db("conf_migrate_whole");
    let dir = tmpdir("migrate_whole");
    write(&dir.join("V1__one.sql"), "CREATE TABLE one (id int);");
    let path = dir.to_str().unwrap();
    let (ok, out) = run(&db, &["migrate", "--migrations-dir", path]);
    assert!(ok, "{out}");

    // Renamed: refused, and the new migration beside it is not applied.
    std::fs::rename(dir.join("V1__one.sql"), dir.join("V1__uno.sql")).unwrap();
    write(&dir.join("V2__two.sql"), "CREATE TABLE two (id int);");
    let (ok, out) = run(&db, &["migrate", "--migrations-dir", path, "--check"]);
    assert!(!ok, "{out}");
    assert!(out.contains("would apply V2__two"), "{out}");
    assert!(out.contains("already applied as \"one\""), "{out}");
    let (ok, out) = run(&db, &["migrate", "--migrations-dir", path]);
    assert!(!ok && out.contains("nothing was applied"), "{out}");
    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let two: bool = client
        .query_one("SELECT to_regclass('public.two') IS NOT NULL", &[])
        .unwrap()
        .get(0);
    assert!(!two, "a refused run applied V2");

    // Fails on the second of two: the first commits, the run stops there,
    // and running again resumes once the broken one is fixed. (One
    // transaction for the whole run would refuse a migration that uses an
    // enum value an earlier one added.)
    std::fs::rename(dir.join("V1__uno.sql"), dir.join("V1__one.sql")).unwrap();
    write(
        &dir.join("V3__broken.sql"),
        "CREATE TABLE three (id no_such_type);",
    );
    let (ok, out) = run(&db, &["migrate", "--migrations-dir", path]);
    assert!(!ok, "{out}");
    let recorded: i64 = client
        .query_one("SELECT count(*) FROM refinery_schema_history", &[])
        .unwrap()
        .get(0);
    assert_eq!(recorded, 2, "V1 and V2 are recorded, V3 is not");
    write(
        &dir.join("V3__broken.sql"),
        "CREATE TYPE mood AS ENUM ('calm'); ALTER TYPE mood ADD VALUE 'busy';",
    );
    write(
        &dir.join("V4__uses_the_value.sql"),
        "CREATE TABLE four (m mood DEFAULT 'busy');",
    );
    let (ok, out) = run(&db, &["migrate", "--migrations-dir", path]);
    assert!(
        ok,
        "resumed, an added enum value usable by the next migration: {out}"
    );

    // `--check` changes nothing, on a database never migrated either.
    let empty = fresh_db("conf_migrate_check_only");
    let (ok, out) = run(&empty, &["migrate", "--migrations-dir", path, "--check"]);
    assert!(ok && out.contains("would apply V1__one"), "{out}");
    let mut client = postgres::Client::connect(&empty, postgres::NoTls).unwrap();
    let history: bool = client
        .query_one(
            "SELECT to_regclass('public.refinery_schema_history') IS NOT NULL",
            &[],
        )
        .unwrap()
        .get(0);
    assert!(!history, "--check created the history table");
}

/// `donat --version` says which engine this is, as `/v1/version` does: the
/// release tag an image was built for, else the crate's version.
#[test]
fn the_binary_says_its_version() {
    let out = Command::new(engine_binary())
        .arg("--version")
        .output()
        .expect("spawn donat");
    assert!(out.status.success(), "{out:?}");
    let printed = String::from_utf8_lossy(&out.stdout);
    let version = printed
        .trim()
        .strip_prefix("donat ")
        .unwrap_or_else(|| panic!("{printed}"));
    // MAJOR.MINOR.PATCH, with a pre-release suffix for an `-rc` tag.
    let core = version.split(['-', '+']).next().unwrap_or_default();
    assert!(
        core.split('.').count() == 3 && core.split('.').all(|p| p.parse::<u32>().is_ok()),
        "{printed}"
    );
}

/// Adopting an existing schema (`DONAT_ADOPT_EXISTING_SCHEMA`) looks only at
/// the application's tables: on a fresh database migrated engine-first, the
/// engine's own schemas are not mistaken for one, and the application's
/// migrations run.
#[test]
fn adoption_does_not_mistake_the_engines_schema_for_the_applications() {
    let db = fresh_db("conf_migrate_adopt_engine_first");
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let app = tmpdir("adopt_engine_first");
    write(&app.join("V1__widget.sql"), "CREATE TABLE widget (id int);");
    let adopt = [("DONAT_ADOPT_EXISTING_SCHEMA", "true")];
    for dir in [engine.to_str().unwrap(), app.to_str().unwrap()] {
        let (ok, out) = run_with_env(&db, &["migrate", "--migrations-dir", dir], &adopt);
        assert!(ok, "{dir}: {out}");
    }
    let mut client = postgres::Client::connect(&db, postgres::NoTls).unwrap();
    let made: bool = client
        .query_one("SELECT to_regclass('public.widget') IS NOT NULL", &[])
        .unwrap()
        .get(0);
    assert!(
        made,
        "the application's migration was adopted instead of run"
    );
}
