//! An approved call to a company MCP server held per person (spec 021 §6,
//! ADR api-surfaces/034): the call is the requester's, so it is sent with the
//! requester's own account, never the approver's — who needs no account at
//! the server at all.
//!
//! A requester whose account is not connected has nothing sent, and the
//! request waits again, saying why to both people; once they connect it, the
//! next approval sends the call. A 401 is refreshed and replayed once and,
//! refused again, waits too (a 401 means not processed). A 403 is a refusal,
//! recorded failed; a call sent with no answer stays `dispatched` and is never
//! sent again.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use donat_conformance::{Running, Suite};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

use crate::mcp_gateway_oauth::{
    CREDENTIAL_KEY, Seen, donat_command, mcp_stub, pin, run_authorize, token_endpoint,
};

/// `mcp.yaml`: `jira` called with each person's own account, its `search`
/// published as `jira_file` to `user`, every call of which waits for a
/// `status_editor` when `approval` is given.
fn mcp_yaml(base: &str, token_url: &str, approval: bool) -> String {
    let approval = if approval {
        ", approval: { by: [status_editor] }"
    } else {
        ""
    };
    format!(
        "\
upstreams:
  - name: jira
    url: {base}/jira/mcp
    transport: streamable_http
    timeout_seconds: 2
    credential:
      oauth2:
        holder: person
        authorization_endpoint: http://127.0.0.1:9/authorize
        token_endpoint: {token_url}
        redirect_uri: http://127.0.0.1:9/callback
        client_id: {{ value_from_env: UPSTREAM_CLIENT_ID }}
        scopes: [read]
    tools:
      - {{ upstream: search, name: jira_file, permissions: [user]{approval} }}
  - name: wiki
    url: {base}/wiki/mcp
    transport: streamable_http
    credential:
      oauth2:
        holder: deployment
        authorization_endpoint: http://127.0.0.1:9/authorize
        token_endpoint: {token_url}
        redirect_uri: http://127.0.0.1:9/callback
        client_id: {{ value_from_env: UPSTREAM_CLIENT_ID }}
        scopes: [read]
    tools:
      - {{ upstream: search, name: wiki_file, permissions: [user]{approval} }}
"
    )
}

/// The metadata directory `donat connector authorize` is pointed at.
fn cli_metadata(base: &str, token_url: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "dist_mcp_gateway_approval_person_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("mcp_upstreams")).unwrap();
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(
        dir.join("databases/databases.yaml"),
        "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables: []\n",
    )
    .unwrap();
    std::fs::write(dir.join("mcp.yaml"), mcp_yaml(base, token_url, false)).unwrap();
    for upstream in ["jira", "wiki"] {
        std::fs::write(
            dir.join(format!("mcp_upstreams/{upstream}.yaml")),
            pin(upstream, base),
        )
        .unwrap();
    }
    dir
}

/// `person` connects their own account at `jira` — or, with no person, the
/// operator connects the deployment's at `wiki` — signing in as `code`.
fn connect(s: &Running, dir: &Path, person: Option<&str>, code: &str) {
    let mut command = donat_command(s);
    command.arg("--metadata-dir").arg(dir).args([
        "connector",
        "authorize",
        "--source",
        "default",
        "--instance",
    ]);
    match person {
        Some(person) => command.args(["jira", "--holder", person]),
        None => command.arg("wiki"),
    };
    run_authorize(command, code);
}

fn person(role: &str, subject: &str) -> Vec<(String, String)> {
    vec![
        ("X-Donat-Role".to_string(), role.to_string()),
        ("X-Donat-User-Id".to_string(), subject.to_string()),
    ]
}

fn tool(s: &Running, headers: &[(String, String)], name: &str, arguments: Json) -> Json {
    let (status, resp) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": name, "arguments": arguments } }),
        headers,
    );
    assert_eq!(status, 200, "{resp}");
    resp["result"].clone()
}

/// The `Authorization` of every `tools/call` the stub read since `from`.
fn tool_calls_since(seen: &Seen, from: usize) -> Vec<String> {
    seen.lock().unwrap()[from..]
        .iter()
        .filter(|(_, method, _)| method == "tools/call")
        .map(|(_, _, authorization)| authorization.clone().unwrap_or_default())
        .collect()
}

/// Ask for `jira_file` as `who`: kept, nothing sent. The request's id.
fn ask(s: &Running, seen: &Seen, who: &str, query: &str) -> String {
    ask_for(s, seen, who, "jira_file", query)
}

/// Ask for the upstream tool `name` as `who`: kept, nothing sent. The
/// request's id.
fn ask_for(s: &Running, seen: &Seen, who: &str, name: &str, query: &str) -> String {
    let before = seen.lock().unwrap().len();
    let waiting = tool(s, &person("user", who), name, json!({ "query": query }));
    assert_eq!(waiting["isError"], json!(false), "{waiting}");
    let approval = &waiting["structuredContent"]["approval"];
    assert_eq!(approval["status"], json!("pending"), "{waiting}");
    assert_eq!(
        seen.lock().unwrap().len(),
        before,
        "nothing is sent before a decision"
    );
    approval["id"].as_str().unwrap().to_string()
}

/// `who`'s own request `id`, as `list_my_calls` shows it.
fn my_call(s: &Running, who: &str, id: &str) -> Json {
    let mine = tool(
        s,
        &person("user", who),
        "list_my_calls",
        json!({ "id": id }),
    );
    mine["structuredContent"]["calls"][0].clone()
}

#[test]
fn an_approved_call_is_sent_with_the_requesters_own_account() {
    let tokens = token_endpoint();
    let valid: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(
        ["tok-alice-1", "tok-mia-1", "tok-bob-1", "tok-dep-1"]
            .into_iter()
            .map(String::from)
            .collect(),
    ));
    let (base, seen) = mcp_stub(valid.clone());
    let s = Suite::new("mcp_gateway_approval_person")
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env("UPSTREAM_CLIENT_ID", "client-1")
        .start();
    let dir = cli_metadata(&base, &tokens.url);
    // Alice has connected her account; so has Mia, who approves. Bob and Max
    // (who approves too) have not.
    // The operator has connected the deployment's account at `wiki`.
    connect(&s, &dir, Some("alice"), "alice");
    connect(&s, &dir, Some("mia"), "mia");
    connect(&s, &dir, None, "dep");

    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&mcp_yaml(&base, &tokens.url, true))
            .expect("mcp.yaml parses"),
    );
    s.add_metadata_file("mcp_upstreams/jira.yaml", &pin("jira", &base));
    s.add_metadata_file("mcp_upstreams/wiki.yaml", &pin("wiki", &base));

    // 1. Alice's call waits; Mia approves; it is sent once, with Alice's
    //    token — never Mia's, though Mia has one there.
    let id = ask(&s, &seen, "alice", "x");
    let from = seen.lock().unwrap().len();
    let approved = tool(
        &s,
        &person("status_editor", "mia"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(
        approved["structuredContent"],
        json!({ "id": id, "status": "executed" }),
        "{approved}"
    );
    assert_eq!(tool_calls_since(&seen, from), ["Bearer tok-alice-1"]);
    for (_, _, authorization) in &seen.lock().unwrap()[from..] {
        assert_eq!(
            authorization.as_deref(),
            Some("Bearer tok-alice-1"),
            "every request of the call carries the requester's token"
        );
    }
    let call = my_call(&s, "alice", &id);
    assert_eq!(call["status"], json!("executed"), "{call}");
    assert!(
        call["result"]
            .to_string()
            .contains("searched as tok-alice-1"),
        "{call}"
    );
    assert!(call.get("not_made").is_none(), "{call}");

    // 2. Bob has no account: the approval sends nothing, says so to the
    //    approver — who needs no account either — and the call waits again.
    let id = ask(&s, &seen, "bob", "y");
    let from = seen.lock().unwrap().len();
    let refused = tool(
        &s,
        &person("status_editor", "max"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(refused["isError"], json!(true), "{refused}");
    assert_eq!(
        refused["content"][0]["text"],
        json!(format!(
            "call `{id}` was not sent: `bob`'s account at `jira` is not connected; it waits again."
        ))
    );
    assert_eq!(seen.lock().unwrap().len(), from, "nothing reached `jira`");
    let pending = tool(
        &s,
        &person("status_editor", "max"),
        "list_pending_calls",
        json!({}),
    );
    assert!(
        pending["structuredContent"]["calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|call| call["id"] == json!(id)),
        "it waits again: {pending}"
    );
    // Bob is told why, beside his request.
    let call = my_call(&s, "bob", &id);
    assert_eq!(call["status"], json!("pending"), "{call}");
    assert_eq!(call["decided_by"], json!(null), "{call}");
    assert_eq!(
        call["not_made"],
        json!({
            "code": "upstream-not-connected",
            "message": "`jira_file` was approved and not sent: your account at `jira` is not connected; ask whoever operates this deployment to connect it (`donat connector authorize --instance jira --holder <your id>`). It waits for approval again."
        }),
        "{call}"
    );
    // Once Bob connects, the next approval sends it, with his token.
    connect(&s, &dir, Some("bob"), "bob");
    let from = seen.lock().unwrap().len();
    let approved = tool(
        &s,
        &person("status_editor", "max"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(
        approved["structuredContent"],
        json!({ "id": id, "status": "executed" }),
        "{approved}"
    );
    assert_eq!(tool_calls_since(&seen, from), ["Bearer tok-bob-1"]);
    let call = my_call(&s, "bob", &id);
    assert_eq!(call["status"], json!("executed"), "{call}");
    assert!(call.get("not_made").is_none(), "{call}");

    // 3. A 403 is this account refused this call: sent once, recorded failed.
    let id = ask(&s, &seen, "alice", "forbidden");
    let from = seen.lock().unwrap().len();
    let failed = tool(
        &s,
        &person("status_editor", "max"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(failed["isError"], json!(true), "{failed}");
    assert_eq!(
        failed["structuredContent"],
        json!({ "id": id, "status": "failed" }),
        "{failed}"
    );
    assert_eq!(tool_calls_since(&seen, from), ["Bearer tok-alice-1"]);
    let call = my_call(&s, "alice", &id);
    assert_eq!(call["status"], json!("failed"), "{call}");
    assert_eq!(
        call["error"]["message"],
        json!(
            "`jira` refused `jira_file` for your account (HTTP 403): your account there may not do this. Nothing is known to have changed."
        ),
        "{call}"
    );

    // 4. A 401 is refreshed once and replayed once; refused again, nothing was
    //    processed, so the call waits again until Alice connects anew.
    valid.lock().unwrap().insert("tok-alice-2".to_string());
    let id = ask(&s, &seen, "alice", "unauthorized");
    let from = seen.lock().unwrap().len();
    let grants = tokens.grants.lock().unwrap().len();
    let refused = tool(
        &s,
        &person("status_editor", "max"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(refused["isError"], json!(true), "{refused}");
    assert_eq!(
        refused["content"][0]["text"],
        json!(format!(
            "call `{id}` was not made: `jira` refused `alice`'s account, even after it was renewed; it waits again."
        ))
    );
    assert_eq!(
        tool_calls_since(&seen, from),
        ["Bearer tok-alice-1", "Bearer tok-alice-2"],
        "one replay with the renewed token"
    );
    assert_eq!(
        tokens.grants.lock().unwrap().len(),
        grants + 1,
        "one refresh"
    );
    let call = my_call(&s, "alice", &id);
    assert_eq!(call["status"], json!("pending"), "{call}");
    assert_eq!(
        call["not_made"]["code"],
        json!("upstream-not-connected"),
        "{call}"
    );
    // Rejected since, it no longer waits, and says nothing of waiting again.
    let rejected = tool(
        &s,
        &person("status_editor", "max"),
        "reject_call",
        json!({ "id": id, "reason": "not this sprint" }),
    );
    assert_eq!(rejected["isError"], json!(false), "{rejected}");
    let call = my_call(&s, "alice", &id);
    assert_eq!(call["status"], json!("rejected"), "{call}");
    assert!(call.get("not_made").is_none(), "{call}");

    // 5. Sent, and no answer within the timeout: whether it was made is
    //    unknown, so it stays `dispatched` and is never sent again.
    let id = ask(&s, &seen, "alice", "slow");
    let from = seen.lock().unwrap().len();
    let unknown = tool(
        &s,
        &person("status_editor", "max"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(unknown["isError"], json!(true), "{unknown}");
    assert_eq!(
        unknown["content"][0]["text"],
        json!(format!(
            "call `{id}` was sent and no answer came: `jira` did not answer within 2 seconds; whether the call took effect is not known. Whether it was made is unknown; it will not be sent again."
        ))
    );
    let again = tool(
        &s,
        &person("status_editor", "max"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(again["isError"], json!(true), "{again}");
    assert_eq!(
        tool_calls_since(&seen, from).len(),
        1,
        "sent once, never twice"
    );
    assert_eq!(my_call(&s, "alice", &id)["status"], json!("dispatched"));

    // 6. At an upstream the deployment holds one account at, an approved call
    //    is sent with that account, whoever asked and whoever approved.
    let id = ask_for(&s, &seen, "bob", "wiki_file", "z");
    let from = seen.lock().unwrap().len();
    let approved = tool(
        &s,
        &person("status_editor", "mia"),
        "approve_call",
        json!({ "id": id }),
    );
    assert_eq!(
        approved["structuredContent"],
        json!({ "id": id, "status": "executed" }),
        "{approved}"
    );
    assert_eq!(tool_calls_since(&seen, from), ["Bearer tok-dep-1"]);
    assert!(
        my_call(&s, "bob", &id)["result"]
            .to_string()
            .contains("searched as tok-dep-1")
    );
}
