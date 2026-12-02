//! The editors of a deployment's configuration (ADR platform/010, spec 022
//! phase 2): the roles the current release names as `editors` read and write
//! its draft through MCP tools; every other role sees nothing, and nothing
//! written to the draft changes what the deployment serves.

use std::time::{SystemTime, UNIX_EPOCH};

use donat_conformance::{Running, Suite};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value as Json, json};

const KEY: &str = "config-editors-test-key-of-at-least-32-bytes";

const TOOLS: [&str; 22] = [
    "config_list_documents",
    "config_read_document",
    "config_write_document",
    "config_delete_document",
    "config_diff",
    "config_add_table",
    "config_grant_select",
    "config_editors",
    "config_set_editors",
    "config_publish",
    "config_releases",
    "config_republish",
    "config_create_table",
    "config_add_column",
    "config_set_secret",
    "config_secrets",
    "config_delete_secret",
    "config_add_index",
    "config_add_source",
    "config_tables",
    "config_rename_column",
    "config_drop_column",
];

/// A deployment serving its first release, which names `owner` its editor.
fn deployment(name: &str) -> Running {
    let suite = Suite::new(name)
        .from_current_release()
        .env(
            "DONAT_GRAPHQL_JWT_SECRET",
            &json!({ "type": "HS256", "key": KEY }).to_string(),
        )
        .start();
    let output = std::process::Command::new(donat_conformance::engine_binary())
        .args(["config", "init", "--editor", "owner"])
        .env("DONAT_DATABASE_URL", suite.db_url())
        .output()
        .expect("running donat config init");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    suite
}

/// The headers of a person whose verified token grants `roles`, acting as
/// the first of them unless `picked` names another.
fn person(subject: &str, roles: &[&str], picked: Option<&str>) -> Vec<(String, String)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "sub": subject,
        "iat": now,
        "exp": now + 3600,
        "https://donat.io/jwt/claims": {
            "x-donat-allowed-roles": roles,
            "x-donat-default-role": roles[0],
            "x-donat-user-id": subject,
        }
    });
    let token = jsonwebtoken::encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap();
    let mut headers = vec![("Authorization".to_string(), format!("Bearer {token}"))];
    if let Some(role) = picked {
        headers.push(("X-Donat-Role".to_string(), role.to_string()));
    }
    headers
}

fn rpc(s: &Running, headers: &[(String, String)], method: &str, params: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
        headers,
    );
    assert_eq!(status, 200, "{response}");
    response
}

fn listed(s: &Running, headers: &[(String, String)]) -> Vec<String> {
    let response = rpc(s, headers, "tools/list", json!({}));
    response["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("{response}"))
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect()
}

#[track_caller]
fn call(s: &Running, headers: &[(String, String)], name: &str, arguments: Json) -> Json {
    let response = rpc(
        s,
        headers,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    );
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

#[track_caller]
fn answered(result: &Json) -> Json {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"].clone()
}

#[track_caller]
fn refusal(result: &Json) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    result["content"][0]["text"].as_str().unwrap().to_string()
}

fn db(s: &Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).unwrap()
}

#[test]
fn only_an_editor_is_given_the_configuration_tools() {
    let s = deployment("config_editors_gate");
    let owner = person("ann", &["owner"], None);
    let customer = person("bob", &["customer"], None);

    let tools = listed(&s, &owner);
    for tool in TOOLS {
        assert!(tools.contains(&tool.to_string()), "{tool} in {tools:?}");
    }
    let tools = listed(&s, &customer);
    assert!(
        !tools.iter().any(|tool| tool.starts_with("config_")),
        "{tools:?}"
    );

    // A role that is not an editor learns nothing: the answer is the one a
    // name nobody published gets.
    for tool in TOOLS {
        let result = call(&s, &customer, tool, json!({}));
        assert_eq!(refusal(&result), "unknown tool", "{tool}");
    }
    let made_up = call(&s, &customer, "config_no_such_tool", json!({}));
    assert_eq!(refusal(&made_up), "unknown tool");

    // A header picks between the roles a token grants and never adds one.
    let pretending = person("bob", &["customer"], Some("owner"));
    let response = rpc(
        &s,
        &pretending,
        "tools/call",
        json!({ "name": "config_list_documents", "arguments": {} }),
    );
    assert!(response.get("result").is_none(), "{response}");
    assert_eq!(response["error"]["code"], json!(-32602), "{response}");
}

#[test]
fn an_editor_reads_writes_and_diffs_the_draft_and_the_journal_names_them() {
    let s = deployment("config_editors_draft");
    let owner = person("ann", &["owner"], None);

    let documents = answered(&call(&s, &owner, "config_list_documents", json!({})));
    let paths: Vec<&str> = documents["documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|document| document["path"].as_str().unwrap())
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
    assert_eq!(
        answered(&call(&s, &owner, "config_diff", json!({})))["changes"],
        json!([])
    );

    let tables = "- \"!include public_pets.yaml\"\n";
    answered(&call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "databases/default/tables/tables.yaml", "content": tables }),
    ));
    let read = answered(&call(
        &s,
        &owner,
        "config_read_document",
        json!({ "path": "databases/default/tables/tables.yaml" }),
    ));
    assert_eq!(read["content"], json!(tables));
    assert_eq!(
        answered(&call(
            &s,
            &owner,
            "config_delete_document",
            json!({ "path": "permissions.yaml" })
        )),
        json!({ "deleted": true })
    );
    assert_eq!(
        answered(&call(
            &s,
            &owner,
            "config_delete_document",
            json!({ "path": "permissions.yaml" })
        )),
        json!({ "deleted": false })
    );

    let diff = answered(&call(&s, &owner, "config_diff", json!({})));
    assert_eq!(diff["release"], json!(1));
    let changes: Vec<(String, String)> = diff["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            (
                change["path"].as_str().unwrap().to_string(),
                change["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        changes,
        [
            (
                "databases/default/tables/tables.yaml".to_string(),
                "changed".to_string()
            ),
            ("permissions.yaml".to_string(), "deleted".to_string()),
        ]
    );
    assert_eq!(diff["changes"][0]["before"], json!("[]\n"));
    assert_eq!(diff["changes"][0]["after"], json!(tables));

    let journal: Vec<(String, String, String)> = db(&s)
        .query(
            "SELECT actor, action, path FROM donat_config.journal WHERE path IS NOT NULL ORDER BY id",
            &[],
        )
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    assert_eq!(
        journal,
        [
            (
                "ann as owner".to_string(),
                "draft_written".to_string(),
                "databases/default/tables/tables.yaml".to_string()
            ),
            (
                "ann as owner".to_string(),
                "draft_deleted".to_string(),
                "permissions.yaml".to_string()
            ),
        ]
    );
    // The release the deployment serves is untouched.
    let released: String = db(&s)
        .query_one(
            "SELECT content FROM donat_config.release_document
              WHERE release = 1 AND path = 'databases/default/tables/tables.yaml'",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(released, "[]\n");
}

#[test]
fn a_document_the_draft_cannot_keep_is_refused_with_what_is_wrong() {
    let s = deployment("config_editors_refusals");
    let owner = person("ann", &["owner"], None);
    let write = |path: &str, content: &str| {
        call(
            &s,
            &owner,
            "config_write_document",
            json!({ "path": path, "content": content }),
        )
    };

    assert!(refusal(&write("../outside.yaml", "a: 1")).contains("is not a document path"));
    assert!(refusal(&write("/version.yaml", "a: 1")).contains("is not a document path"));
    assert!(refusal(&write("broken.yaml", "a: [1, 2")).contains("is not YAML"));
    assert!(
        refusal(&write("big.yaml", &"#".repeat(61_441))).contains("a document is at most 61440")
    );
    let missing = call(
        &s,
        &owner,
        "config_read_document",
        json!({ "path": "nothing.yaml" }),
    );
    assert!(refusal(&missing).contains("the draft has no document `nothing.yaml`"));

    // The draft keeps two thousand documents; the next one is refused and
    // rewriting one it has is not.
    answered(&call(&s, &owner, "config_list_documents", json!({})));
    db(&s)
        .execute(
            "INSERT INTO donat_config.draft_document (path, content, updated_by)
             SELECT 'filler/' || n || '.yaml', 'a: 1', 'test' FROM generate_series(1, 1995) n",
            &[],
        )
        .unwrap();
    let full = refusal(&write("one-more.yaml", "a: 1"));
    assert!(
        full.contains("the draft already has 2000 documents"),
        "{full}"
    );
    answered(&write("filler/1.yaml", "a: 2"));
}

#[test]
fn what_the_draft_says_is_not_served() {
    let s = deployment("config_editors_not_served");
    db(&s)
        .batch_execute("CREATE TABLE public.pets (id serial PRIMARY KEY, name text NOT NULL)")
        .unwrap();
    let owner = person("ann", &["owner"], None);
    answered(&call(
        &s,
        &owner,
        "config_write_document",
        json!({
            "path": "databases/default/tables/tables.yaml",
            "content": "- table: { schema: public, name: pets }\n  select_permissions:\n    - role: owner\n      permission: { columns: [id, name], filter: {} }\n",
        }),
    ));
    let (status, response) = s.post(
        "/v1/graphql",
        &json!({ "query": "{ pets { id } }" }),
        &owner,
    );
    assert_eq!(status, 200, "{response}");
    assert!(
        response["errors"][0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("pets")),
        "{response}"
    );
}

#[test]
fn an_editor_adds_a_table_and_grants_a_role_by_meaning() {
    let s = deployment("config_editors_verbs");
    let owner = person("ann", &["owner"], None);
    answered(&call(
        &s,
        &owner,
        "config_add_table",
        json!({ "source": "default", "schema": "public", "name": "pets" }),
    ));
    // Asked again, nothing changes.
    assert_eq!(
        answered(&call(
            &s,
            &owner,
            "config_add_table",
            json!({ "source": "default", "schema": "public", "name": "pets" }),
        )),
        json!({ "edits": [] })
    );
    answered(&call(
        &s,
        &owner,
        "config_grant_select",
        json!({ "source": "default", "table": "pets", "role": "customer", "columns": ["name"] }),
    ));
    let unknown = call(
        &s,
        &owner,
        "config_grant_select",
        json!({ "source": "default", "table": "owners", "role": "customer", "columns": ["id"] }),
    );
    assert_eq!(
        refusal(&unknown),
        "source `default` tracks no table `public.owners`; it tracks: public.pets"
    );

    let diff = answered(&call(&s, &owner, "config_diff", json!({})));
    let changes: Vec<(&str, &str)> = diff["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            (
                change["path"].as_str().unwrap(),
                change["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        changes,
        [
            ("databases/default/tables/public_pets.yaml", "added"),
            ("databases/default/tables/tables.yaml", "changed"),
        ]
    );
    assert_eq!(
        diff["changes"][0]["after"],
        json!(
            "table:\n  schema: public\n  name: pets\nselect_permissions:\n- role: customer\n  permission:\n    columns:\n    - name\n    filter: {}\n"
        )
    );
}

#[test]
fn edits_made_at_the_same_time_are_all_kept() {
    let s = deployment("config_editors_concurrent");
    let owner = person("ann", &["owner"], None);
    // Warm the engine before the race, so every call meets it running.
    answered(&call(&s, &owner, "config_list_documents", json!({})));
    let names: Vec<String> = (0..8).map(|n| format!("t{n}")).collect();
    // The suite is not shared between threads; each thread speaks to the
    // engine's address itself, as eight clients would.
    let mcp = format!("{}/mcp", s.base_url());
    std::thread::scope(|scope| {
        for name in &names {
            let (mcp, owner) = (&mcp, &owner);
            scope.spawn(move || {
                let mut request = reqwest::blocking::Client::new()
                    .post(mcp)
                    .header("Accept", "application/json, text/event-stream")
                    .header("MCP-Protocol-Version", "2025-06-18")
                    .json(&json!({
                        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                        "params": { "name": "config_add_table",
                                    "arguments": { "source": "default", "schema": "public", "name": name } }
                    }));
                for (key, value) in owner {
                    request = request.header(key, value);
                }
                let response: Json = request.send().unwrap().json().unwrap();
                answered(&response["result"]);
            });
        }
    });
    let tables = answered(&call(
        &s,
        &owner,
        "config_read_document",
        json!({ "path": "databases/default/tables/tables.yaml" }),
    ));
    let listed = tables["content"].as_str().unwrap();
    for name in &names {
        assert!(
            listed.contains(&format!("public_{name}.yaml")),
            "{name} lost:\n{listed}"
        );
    }
}

#[test]
fn a_release_whose_editor_is_the_unauthenticated_role_does_not_serve() {
    let s = Suite::new("config_editors_anonymous").start();
    let init = std::process::Command::new(donat_conformance::engine_binary())
        .args(["config", "init", "--editor", "anonymous"])
        .env("DONAT_DATABASE_URL", s.db_url())
        .output()
        .unwrap();
    assert!(init.status.success());
    let validated = std::process::Command::new(donat_conformance::engine_binary())
        .args(["--config-source", "database", "validate"])
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")
        .env_remove("DONAT_METADATA_DIR")
        .env_remove("DONAT_CONFIG_SOURCE")
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&validated.stdout),
        String::from_utf8_lossy(&validated.stderr)
    );
    assert!(!validated.status.success(), "{said}");
    assert!(
        said.contains(
            "release 1 names `anonymous` as an editor, and DONAT_GRAPHQL_UNAUTHORIZED_ROLE"
        ),
        "{said}"
    );
}

#[test]
fn an_editor_chooses_the_editors_in_the_draft() {
    let s = deployment("config_editors_choose");
    let owner = person("ann", &["owner"], None);
    assert_eq!(
        answered(&call(&s, &owner, "config_editors", json!({}))),
        json!({ "served": ["owner"], "draft": ["owner"] })
    );
    answered(&call(
        &s,
        &owner,
        "config_set_editors",
        json!({ "editors": ["owner", "analyst"] }),
    ));
    assert_eq!(
        answered(&call(&s, &owner, "config_editors", json!({}))),
        json!({ "served": ["owner"], "draft": ["owner", "analyst"] })
    );
    // Until the draft is published, the served release decides.
    let analyst = person("cid", &["analyst"], None);
    assert!(
        !listed(&s, &analyst)
            .iter()
            .any(|tool| tool.starts_with("config_"))
    );
    let empty = call(&s, &owner, "config_set_editors", json!({ "editors": [] }));
    assert!(refusal(&empty).contains("name at least one editor"));
}
