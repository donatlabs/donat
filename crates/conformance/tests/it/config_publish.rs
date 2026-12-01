//! Publishing the configuration (ADR platform/010, spec 022 phase 3): an
//! editor queues the draft as a release, the applier (`donat apply`) checks
//! it against the database and makes it current or refuses it with the
//! reason, and the serving process swaps to the new current release without
//! a restart. An earlier release is published again to undo a change.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use donat_conformance::{Running, Suite};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value as Json, json};

const KEY: &str = "config-publish-test-key-of-at-least-32-bytes";

fn jwt_secret() -> String {
    json!({ "type": "HS256", "key": KEY }).to_string()
}

/// A deployment serving its first release, `owner` its editor, with a table
/// of pets in its database that the release does not track yet.
fn deployment(name: &str) -> Running {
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
    db(&suite)
        .batch_execute(
            "CREATE TABLE public.pets (id serial PRIMARY KEY, name text NOT NULL, owner text NOT NULL);
             INSERT INTO public.pets (name, owner) VALUES ('Rex', 'bob'), ('Tom', 'eve');",
        )
        .unwrap();
    suite
}

fn db(s: &Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).unwrap()
}

fn person(subject: &str, role: &str) -> Vec<(String, String)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "sub": subject, "iat": now, "exp": now + 3600,
        "https://donat.io/jwt/claims": {
            "x-donat-allowed-roles": [role],
            "x-donat-default-role": role,
            "x-donat-user-id": subject,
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
fn call(s: &Running, headers: &[(String, String)], name: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": name, "arguments": arguments } }),
        headers,
    );
    assert_eq!(status, 200, "{response}");
    response["result"].clone()
}

#[track_caller]
fn answered(result: Json) -> Json {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"].clone()
}

#[track_caller]
fn refusal(result: Json) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    result["content"][0]["text"].as_str().unwrap().to_string()
}

/// Run the applier once, as a deployment runs it beside `serve`.
fn apply(s: &Running) -> String {
    let output = std::process::Command::new(donat_conformance::engine_binary())
        .args(["apply", "--once"])
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_JWT_SECRET", jwt_secret())
        .env_remove("DONAT_METADATA_DIR")
        .env_remove("DONAT_CONFIG_SOURCE")
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{said}");
    said
}

fn release(s: &Running, owner: &[(String, String)], number: i64) -> Json {
    let releases = answered(call(s, owner, "config_releases", json!({})));
    releases["releases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|release| release["number"] == json!(number))
        .cloned()
        .unwrap_or_else(|| panic!("no release {number}: {releases}"))
}

/// What `customer` reads of the pets, or the error the engine answers.
fn customer_pets(s: &Running) -> Json {
    let (_, response) = s.post(
        "/v1/graphql",
        &json!({ "query": "{ pets { name } }" }),
        &person("bob", "customer"),
    );
    response
}

/// The serving process swaps on the applier's notification, not on a
/// request: wait for what it serves to change, with a deadline.
fn until_served(s: &Running, served: impl Fn(&Json) -> bool) -> Json {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let response = customer_pets(s);
        if served(&response) || Instant::now() > deadline {
            return response;
        }
        // gate:timing polls the engine for the swap the applier announced
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The owner's agent tracks the pets and lets a customer read their own.
fn track_pets(s: &Running, owner: &[(String, String)]) {
    answered(call(
        s,
        owner,
        "config_add_table",
        json!({ "source": "default", "schema": "public", "name": "pets" }),
    ));
    answered(call(
        s,
        owner,
        "config_grant_select",
        json!({ "source": "default", "table": "pets", "role": "customer", "columns": ["name"],
                "filter": { "owner": { "_eq": "X-Donat-User-Id" } } }),
    ));
}

#[test]
fn a_published_draft_is_applied_and_served_without_a_restart() {
    let s = deployment("config_publish_served");
    let owner = person("ann", "owner");
    track_pets(&s, &owner);
    assert!(
        customer_pets(&s)["errors"].is_array(),
        "nothing is served before publishing"
    );

    assert_eq!(
        answered(call(&s, &owner, "config_publish", json!({}))),
        json!({ "release": 2, "state": "queued" })
    );
    let queued = release(&s, &owner, 2);
    assert_eq!(
        (queued["state"].clone(), queued["current"].clone()),
        (json!("queued"), json!(false))
    );
    // While it waits, the draft is what the applier decides about.
    let waiting = refusal(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "notes.yaml", "content": "a: 1" }),
    ));
    assert!(
        waiting.contains("release 2 is waiting for the applier"),
        "{waiting}"
    );
    let again = refusal(call(&s, &owner, "config_publish", json!({})));
    assert!(
        again.contains("release 2 is waiting for the applier"),
        "{again}"
    );

    let said = apply(&s);
    assert!(said.contains("release 2 applied"), "{said}");
    let applied = release(&s, &owner, 2);
    assert_eq!(
        (applied["state"].clone(), applied["current"].clone()),
        (json!("applied"), json!(true))
    );

    let served = until_served(&s, |response| response["data"].is_object());
    assert_eq!(served, json!({ "data": { "pets": [{ "name": "Rex" }] } }));
    // The draft starts again from what is served.
    assert_eq!(
        answered(call(&s, &owner, "config_diff", json!({})))["changes"],
        json!([])
    );
    let journal: Vec<(String, String)> = db(&s)
        .query(
            "SELECT actor, action FROM donat_config.journal WHERE release = 2 ORDER BY id",
            &[],
        )
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(
        journal,
        [
            ("ann as owner".to_string(), "published".to_string()),
            ("applier".to_string(), "applied".to_string())
        ]
    );
}

#[test]
fn a_release_the_database_does_not_hold_is_refused_and_nothing_changes() {
    let s = deployment("config_publish_refused");
    let owner = person("ann", "owner");
    answered(call(
        &s,
        &owner,
        "config_add_table",
        json!({ "source": "default", "schema": "public", "name": "owners" }),
    ));
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);

    let refused = release(&s, &owner, 2);
    assert_eq!(
        (refused["state"].clone(), refused["current"].clone()),
        (json!("refused"), json!(false))
    );
    let outcome = refused["outcome"].as_str().unwrap();
    assert!(
        outcome.contains("owners"),
        "the refusal names what is wrong: {outcome}"
    );
    assert!(release(&s, &owner, 1)["current"] == json!(true));
    // The editor's work is still in the draft, to fix and publish again.
    let changes = answered(call(&s, &owner, "config_diff", json!({})))["changes"].clone();
    assert_eq!(changes.as_array().unwrap().len(), 2, "{changes}");
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "databases/default/tables/tables.yaml", "content": "[]\n" }),
    ));
}

#[test]
fn a_draft_that_cannot_be_published_is_said_at_once() {
    let s = deployment("config_publish_refusals");
    let owner = person("ann", "owner");
    let nothing = refusal(call(&s, &owner, "config_publish", json!({})));
    assert!(nothing.contains("there is nothing to publish"), "{nothing}");

    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "databases/default/tables/tables.yaml",
                "content": "- \"!include missing.yaml\"\n" }),
    ));
    let broken = refusal(call(&s, &owner, "config_publish", json!({})));
    assert!(broken.contains("the draft does not load"), "{broken}");

    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "databases/default/tables/tables.yaml", "content": "[]\n" }),
    ));
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "configuration.yaml", "content": "editors: []\n" }),
    ));
    let nobody = refusal(call(&s, &owner, "config_publish", json!({})));
    assert!(nobody.contains("names no editor"), "{nobody}");
    let count: i64 = db(&s)
        .query_one("SELECT count(*) FROM donat_config.release", &[])
        .unwrap()
        .get(0);
    assert_eq!(count, 1, "nothing was queued");
}

#[test]
fn an_earlier_release_published_again_undoes_a_change() {
    let s = deployment("config_publish_undo");
    let owner = person("ann", "owner");
    track_pets(&s, &owner);
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    until_served(&s, |response| response["data"].is_object());

    // An unpublished change is not dropped silently.
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "notes.yaml", "content": "a: 1\n" }),
    ));
    let kept = refusal(call(
        &s,
        &owner,
        "config_republish",
        json!({ "release": 1 }),
    ));
    assert!(kept.contains("changes that are not published"), "{kept}");
    assert_eq!(
        answered(call(
            &s,
            &owner,
            "config_republish",
            json!({ "release": 1, "discard_draft": true })
        )),
        json!({ "release": 3, "state": "queued" })
    );
    apply(&s);
    assert_eq!(release(&s, &owner, 3)["current"], json!(true));
    let undone = until_served(&s, |response| response["errors"].is_array());
    assert!(undone["errors"].is_array(), "{undone}");
    assert_eq!(
        answered(call(&s, &owner, "config_diff", json!({})))["changes"],
        json!([])
    );
}

#[test]
fn editors_chosen_in_the_draft_edit_once_it_is_served() {
    let s = deployment("config_publish_editors");
    let owner = person("ann", "owner");
    let analyst = person("cid", "analyst");
    let lists_tools = |headers: &[(String, String)]| {
        let (_, response) = s.post(
            "/mcp",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            headers,
        );
        response["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == json!("config_publish"))
    };
    assert!(!lists_tools(&analyst));
    answered(call(
        &s,
        &owner,
        "config_set_editors",
        json!({ "editors": ["analyst"] }),
    ));
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !lists_tools(&analyst) && Instant::now() < deadline {
        // gate:timing polls the engine for the swap the applier announced
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        lists_tools(&analyst),
        "the analyst edits once the release is served"
    );
    assert!(!lists_tools(&owner), "the owner, left out, no longer does");
}

#[test]
fn a_release_a_serving_process_cannot_serve_leaves_it_serving_the_one_before() {
    // The serving process lets unauthenticated requests in as `anonymous`;
    // the applier was started without that setting, so it cannot see that
    // the release hands the configuration to anyone.
    let suite = Suite::new("config_publish_unserved")
        .from_current_release()
        .env("DONAT_GRAPHQL_JWT_SECRET", &jwt_secret())
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
        .start();
    let init = std::process::Command::new(donat_conformance::engine_binary())
        .args(["config", "init", "--editor", "owner"])
        .env("DONAT_DATABASE_URL", suite.db_url())
        .output()
        .unwrap();
    assert!(init.status.success());
    let owner = person("ann", "owner");
    answered(call(
        &suite,
        &owner,
        "config_set_editors",
        json!({ "editors": ["owner", "anonymous"] }),
    ));
    answered(call(&suite, &owner, "config_publish", json!({})));
    apply(&suite);
    assert_eq!(release(&suite, &owner, 2)["current"], json!(true));

    let deadline = Instant::now() + Duration::from_secs(30);
    let outcome = loop {
        let outcome = release(&suite, &owner, 2)["outcome"].clone();
        if outcome.is_string() || Instant::now() > deadline {
            break outcome;
        }
        // gate:timing polls the engine for the swap the applier announced
        std::thread::sleep(Duration::from_millis(100));
    };
    let outcome = outcome.as_str().unwrap_or_default();
    assert!(
        outcome.contains("a serving process could not serve release 2, and serves the one before"),
        "{outcome}"
    );
    assert!(
        outcome.contains("names `anonymous` as an editor"),
        "{outcome}"
    );
    // Nobody unauthenticated is given the tools: the process kept release 1.
    let (_, listed) = suite.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        &[],
    );
    assert!(!listed.to_string().contains("config_publish"), "{listed}");
    let journal: i64 = db(&suite)
        .query_one(
            "SELECT count(*) FROM donat_config.journal WHERE action = 'unserved' AND release = 2",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(journal, 1, "said once, not on every look");
}
