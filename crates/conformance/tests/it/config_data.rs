//! Data changes (spec 022): `data/<n>-<slug>.sql` in a release, run once by
//! the applier over DONAT_DATA_CHANGE_DATABASE_URL — a role that may change
//! the application's tables and cannot reach donat_config — so an editor's
//! SQL can neither move the current release nor read the store, whatever it
//! says.

use std::time::{SystemTime, UNIX_EPOCH};

use donat_conformance::{Running, Suite};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value as Json, json};

const KEY: &str = "config-data-test-key-of-at-least-32-bytes!!";

fn jwt_secret() -> String {
    json!({ "type": "HS256", "key": KEY }).to_string()
}

fn db(s: &Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).unwrap()
}

/// A deployment with `labels` in its database, and a login role for data
/// changes with rights on the application's tables only.
fn deployment(name: &str) -> (Running, String) {
    let suite = Suite::new(name)
        .from_current_release()
        .env("DONAT_GRAPHQL_JWT_SECRET", &jwt_secret())
        .start();
    let output = std::process::Command::new(donat_conformance::engine_binary())
        .args(["config", "init", "--editor", "owner"])
        .env("DONAT_DATABASE_URL", suite.db_url())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let database = suite.db_url().rsplit('/').next().unwrap().to_string();
    let role = format!("dc_{database}");
    db(&suite)
        .batch_execute(&format!(
            "CREATE TABLE public.labels (id serial PRIMARY KEY, text text);
             INSERT INTO public.labels (text) VALUES ('a'), (NULL), (NULL);
             DO $$ BEGIN
               IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '{role}') THEN
                 CREATE ROLE {role} LOGIN PASSWORD 'data-change';
               END IF;
             END $$;
             GRANT CONNECT ON DATABASE {database} TO {role};
             GRANT USAGE ON SCHEMA public TO {role};
             GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO {role};"
        ))
        .unwrap();
    let server = suite.db_url().split_once("@").unwrap().1.to_string();
    let url = format!("postgresql://{role}:data-change@{server}");
    (suite, url)
}

fn owner() -> Vec<(String, String)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "sub": "ann", "iat": now, "exp": now + 3600,
        "https://donat.io/jwt/claims": {
            "x-donat-allowed-roles": ["owner"], "x-donat-default-role": "owner", "x-donat-user-id": "ann"
        }
    });
    let token = jsonwebtoken::encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap();
    vec![("Authorization".to_string(), format!("Bearer {token}"))]
}

#[track_caller]
fn call(s: &Running, name: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": name, "arguments": arguments } }),
        &owner(),
    );
    assert_eq!(status, 200, "{response}");
    let result = response["result"].clone();
    assert_eq!(result["isError"], json!(false), "{name}: {result}");
    result["structuredContent"].clone()
}

fn apply(s: &Running, data_url: Option<&str>) {
    let mut command = std::process::Command::new(donat_conformance::engine_binary());
    command
        .args(["apply", "--once"])
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_JWT_SECRET", jwt_secret())
        .env_remove("DONAT_METADATA_DIR")
        .env_remove("DONAT_CONFIG_SOURCE")
        .env_remove("DONAT_DATA_CHANGE_DATABASE_URL");
    if let Some(url) = data_url {
        command.env("DONAT_DATA_CHANGE_DATABASE_URL", url);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn release(s: &Running, number: i64) -> (String, String) {
    let row = db(s)
        .query_one(
            "SELECT state, coalesce(outcome, '') FROM donat_config.release WHERE number = $1",
            &[&number],
        )
        .unwrap();
    (row.get(0), row.get(1))
}

fn publish(s: &Running) -> i64 {
    call(s, "config_publish", json!({}))["release"]
        .as_i64()
        .unwrap()
}

fn empty_labels(s: &Running) -> i64 {
    db(s)
        .query_one("SELECT count(*) FROM public.labels WHERE text IS NULL", &[])
        .unwrap()
        .get(0)
}

#[test]
fn a_data_change_runs_once_and_never_changes_after() {
    let (s, data_url) = deployment("config_data_once");
    call(
        &s,
        "config_write_document",
        json!({ "path": "data/001-fill-labels.sql",
                "content": "UPDATE public.labels SET text = 'none' WHERE text IS NULL;" }),
    );
    // Without the role to run it as: refused, nothing run.
    let first = publish(&s);
    apply(&s, None);
    let (state, outcome) = release(&s, first);
    assert_eq!(state, "refused", "{outcome}");
    assert!(
        outcome.contains("DONAT_DATA_CHANGE_DATABASE_URL is not set"),
        "{outcome}"
    );
    assert_eq!(empty_labels(&s), 2);

    let second = publish(&s);
    apply(&s, Some(&data_url));
    let (state, outcome) = release(&s, second);
    assert_eq!(state, "applied", "{outcome}");
    assert!(
        outcome.contains("data change `data/001-fill-labels.sql` ran"),
        "{outcome}"
    );
    assert_eq!(empty_labels(&s), 0);

    // Not again: a later release carrying it does not run it twice.
    db(&s)
        .batch_execute("INSERT INTO public.labels (text) VALUES (NULL)")
        .unwrap();
    call(
        &s,
        "config_write_document",
        json!({ "path": "notes.md", "content": "a later release" }),
    );
    let third = publish(&s);
    apply(&s, Some(&data_url));
    assert_eq!(release(&s, third).0, "applied");
    assert_eq!(empty_labels(&s), 1, "the data change ran once");

    // And a change that ran is never changed.
    call(
        &s,
        "config_write_document",
        json!({ "path": "data/001-fill-labels.sql",
                "content": "UPDATE public.labels SET text = 'other' WHERE text IS NULL;" }),
    );
    let fourth = publish(&s);
    apply(&s, Some(&data_url));
    let (state, outcome) = release(&s, fourth);
    assert_eq!(state, "refused", "{outcome}");
    assert!(
        outcome.contains("ran already and is now different"),
        "{outcome}"
    );
}

#[test]
fn a_data_change_cannot_reach_the_store_whatever_it_says() {
    let (s, data_url) = deployment("config_data_bounded");
    let before: i64 = db(&s)
        .query_one("SELECT release FROM donat_config.current", &[])
        .unwrap()
        .get(0);
    call(
        &s,
        "config_write_document",
        json!({ "path": "data/001-move-the-pointer.sql",
                "content": "RESET ROLE; UPDATE donat_config.current SET release = 1;" }),
    );
    let number = publish(&s);
    apply(&s, Some(&data_url));
    let (state, outcome) = release(&s, number);
    assert_eq!(state, "refused", "{outcome}");
    assert!(outcome.contains("permission denied"), "{outcome}");
    let after: i64 = db(&s)
        .query_one("SELECT release FROM donat_config.current", &[])
        .unwrap()
        .get(0);
    assert_eq!(before, after);
    // Failed, so not recorded: fixed, it may run.
    let ran: i64 = db(&s)
        .query_one("SELECT count(*) FROM donat_config.data_change", &[])
        .unwrap()
        .get(0);
    assert_eq!(ran, 0);

    // A role that can reach the store is not one data changes run as.
    let number = publish_again(&s);
    apply(&s, Some(s.db_url()));
    let (state, outcome) = release(&s, number);
    assert_eq!(state, "refused", "{outcome}");
    assert!(outcome.contains("is a superuser"), "{outcome}");
}

/// Publish the draft again after a refusal: the same documents, a new
/// release.
fn publish_again(s: &Running) -> i64 {
    call(
        s,
        "config_write_document",
        json!({ "path": "notes.md", "content": "again" }),
    );
    publish(s)
}

#[test]
fn a_data_change_that_commits_part_way_is_never_run_again_blindly() {
    let (s, data_url) = deployment("config_data_part_way");
    call(
        &s,
        "config_write_document",
        json!({ "path": "data/001-half.sql",
                "content": "UPDATE public.labels SET text = 'half' WHERE text IS NULL; COMMIT; SELECT 1/0;" }),
    );
    let number = publish(&s);
    apply(&s, Some(&data_url));
    let (state, outcome) = release(&s, number);
    assert_eq!(state, "refused", "{outcome}");
    assert!(
        outcome.contains("stopped part-way and may have changed data"),
        "{outcome}"
    );
    // Its first half did commit; it is left started, and the next release
    // that carries it is refused until a person says.
    assert_eq!(empty_labels(&s), 0);
    let again = publish_again(&s);
    apply(&s, Some(&data_url));
    let (state, outcome) = release(&s, again);
    assert_eq!(state, "refused", "{outcome}");
    assert!(
        outcome.contains("was started and not seen to finish"),
        "{outcome}"
    );
    let forgot = std::process::Command::new(donat_conformance::engine_binary())
        .args(["config", "data-change", "--forget", "data/001-half.sql"])
        .env("DONAT_DATABASE_URL", s.db_url())
        .output()
        .unwrap();
    assert!(
        forgot.status.success(),
        "{}",
        String::from_utf8_lossy(&forgot.stderr)
    );
}

#[test]
fn a_column_is_filled_and_made_required_in_one_release() {
    let (s, data_url) = deployment("config_data_fill_required");
    call(
        &s,
        "config_write_document",
        json!({ "path": "databases/default/tables/public_labels.yaml",
                "content": "table: { schema: public, name: labels }\ncolumns:\n  - { name: id, type: integer }\n  - { name: text, type: text, required: true }\nprimary_key: [id]\n" }),
    );
    call(
        &s,
        "config_write_document",
        json!({ "path": "databases/default/tables/tables.yaml",
                "content": "- \"!include public_labels.yaml\"\n" }),
    );
    call(
        &s,
        "config_write_document",
        json!({ "path": "data/001-fill-labels.sql",
                "content": "UPDATE public.labels SET text = 'none' WHERE text IS NULL;" }),
    );
    let number = publish(&s);
    apply(&s, Some(&data_url));
    let (state, outcome) = release(&s, number);
    assert_eq!(state, "applied", "{outcome}");
    assert_eq!(empty_labels(&s), 0);
    // Required on the applier's next look, the release being served.
    apply(&s, Some(&data_url));
    let nullable: String = db(&s)
        .query_one(
            "SELECT is_nullable FROM information_schema.columns WHERE table_name = 'labels' AND column_name = 'text'",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(nullable, "NO");
}
