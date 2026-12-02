//! Facts an agent remembers for the person it works for (ADR
//! api-surfaces/030): `remember_fact` and `recall_facts`, served to the roles
//! `context.store_query` admits and kept in the engine's `donat.agent_fact`.
//!
//! A fact is the caller's alone — role, person and tenant come from the
//! verified session — and a newer fact on the same topic about the same thing
//! closes the older one instead of deleting it.

use std::process::Command;

use donat_conformance::{Running, Suite, engine_binary};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

const MCP: &str = "\
tools:
  - name: pets_available
    description: List available pets by id.
    source: { saved_query: { collection: agent, query: AvailablePets } }
    permissions: [user, viewer]
    arguments: { limit: Maximum number of pets. }
context:
  permissions: [user, viewer]
  store_query:
    permissions: [user]
";

fn served(suite: &str, mcp: &str) -> Running {
    let s = Suite::new(suite).start();
    s.setup_v1q("mcp/stored_queries/setup.yaml");
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(mcp).expect("mcp.yaml parses"));
    s
}

fn as_person(role: &str, subject: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![("X-Donat-Role".to_string(), role.to_string())];
    if let Some(subject) = subject {
        headers.push(("X-Donat-User-Id".to_string(), subject.to_string()));
    }
    headers
}

#[track_caller]
fn call(s: &Running, role: &str, subject: Option<&str>, tool: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": tool, "arguments": arguments } }),
        &as_person(role, subject),
    );
    assert_eq!(status, 200, "{response}");
    response["result"].clone()
}

#[track_caller]
fn structured(result: &Json) -> Json {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"].clone()
}

#[track_caller]
fn message(result: &Json) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn remember(about: &str, topic: &str, fact: &str) -> Json {
    json!({ "about": about, "topic": topic, "fact": fact })
}

/// `(about, topic, fact)` of every fact `recall_facts` returns.
#[track_caller]
fn recalled(
    s: &Running,
    role: &str,
    subject: &str,
    arguments: Json,
) -> Vec<(String, String, String)> {
    let answer = structured(&call(s, role, Some(subject), "recall_facts", arguments));
    answer["facts"]
        .as_array()
        .unwrap_or_else(|| panic!("recall_facts returns a list: {answer}"))
        .iter()
        .map(|fact| {
            assert!(
                fact["since"]
                    .as_str()
                    .is_some_and(|since| since.ends_with('Z')),
                "{fact}"
            );
            (
                fact["about"].as_str().unwrap().to_string(),
                fact["topic"].as_str().unwrap().to_string(),
                fact["fact"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn triple(about: &str, topic: &str, fact: &str) -> (String, String, String) {
    (about.to_string(), topic.to_string(), fact.to_string())
}

#[test]
fn a_fact_is_remembered_replaced_and_recalled_for_its_person_alone() {
    let s = served("agent_facts", MCP);

    let first = call(
        &s,
        "user",
        Some("alice"),
        "remember_fact",
        remember("customer 42", "Payment", "pays by card"),
    );
    assert_eq!(
        structured(&first),
        json!({ "remembered": true, "replaced": false })
    );
    let other = call(
        &s,
        "user",
        Some("alice"),
        "remember_fact",
        remember("customer 7", "contact", "call after 5pm"),
    );
    assert_eq!(
        structured(&other),
        json!({ "remembered": true, "replaced": false })
    );
    // The same topic about the same thing: the newer fact closes the older.
    let newer = call(
        &s,
        "user",
        Some("alice"),
        "remember_fact",
        remember("customer 42", "payment", "pays by bank transfer"),
    );
    assert_eq!(
        structured(&newer),
        json!({ "remembered": true, "replaced": true })
    );

    assert_eq!(
        recalled(&s, "user", "alice", json!({})),
        vec![
            triple("customer 42", "payment", "pays by bank transfer"),
            triple("customer 7", "contact", "call after 5pm"),
        ]
    );
    assert_eq!(
        recalled(&s, "user", "alice", json!({ "about": "customer 42" })),
        vec![triple("customer 42", "payment", "pays by bank transfer")]
    );
    assert_eq!(
        recalled(&s, "user", "alice", json!({ "limit": 1 })).len(),
        1
    );
    // Another person of the same role is shown nothing of alice's.
    assert!(recalled(&s, "user", "bob", json!({})).is_empty());

    // The older fact is kept as history, closed; one live fact per topic.
    let mut db = postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect");
    let rows: Vec<(String, bool)> = db
        .query(
            "SELECT fact, invalid_at IS NOT NULL FROM donat.agent_fact \
             WHERE about = 'customer 42' ORDER BY valid_at",
            &[],
        )
        .unwrap()
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("pays by card".to_string(), true),
            ("pays by bank transfer".to_string(), false)
        ]
    );
    let subjects: Vec<String> = db
        .query(
            "SELECT DISTINCT role || '/' || subject FROM donat.agent_fact",
            &[],
        )
        .unwrap()
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(subjects, vec!["user/alice".to_string()]);
}

#[test]
fn every_fact_refusal_says_why() {
    let s = served("agent_facts_refused", MCP);

    // A role whose agent may not store is not offered the tools, and a call
    // to one is refused like any tool it is not given.
    let (_, listed) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        &as_person("viewer", None),
    );
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(
        !names.contains(&"remember_fact") && !names.contains(&"recall_facts"),
        "{names:?}"
    );
    assert_eq!(
        message(&call(
            &s,
            "viewer",
            Some("vic"),
            "remember_fact",
            remember("a", "b", "c")
        )),
        "tool is not available for this role"
    );
    let (_, listed) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        &as_person("user", None),
    );
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(
        names.contains(&"remember_fact") && names.contains(&"recall_facts"),
        "{names:?}"
    );

    assert_eq!(
        message(&call(
            &s,
            "user",
            None,
            "remember_fact",
            remember("a", "b", "c")
        )),
        "your session names no person, so there is nobody to remember this for"
    );
    assert_eq!(
        message(&call(
            &s,
            "user",
            Some("alice"),
            "remember_fact",
            json!({ "about": "a", "topic": "b" })
        )),
        "missing required argument 'fact'"
    );
    assert_eq!(
        message(&call(
            &s,
            "user",
            Some("alice"),
            "remember_fact",
            remember("a", "b", "two\nlines")
        )),
        "'fact' must be one line of visible text"
    );
    assert_eq!(
        message(&call(
            &s,
            "user",
            Some("alice"),
            "remember_fact",
            remember(&"x".repeat(129), "b", "c")
        )),
        "'about' must be at most 128 bytes"
    );
    assert_eq!(
        message(&call(
            &s,
            "user",
            Some("alice"),
            "recall_facts",
            json!({ "limit": 0 })
        )),
        "'limit' must be an integer from 1 to 100"
    );
    let mut db = postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect");
    let count: i64 = db
        .query_one("SELECT count(*) FROM donat.agent_fact", &[])
        .unwrap()
        .get(0);
    assert_eq!(count, 0, "a refusal writes nothing");
}

#[test]
fn the_fact_tools_are_absent_without_store_query() {
    let without = MCP.replace("  store_query:\n    permissions: [user]\n", "");
    let s = served("agent_facts_absent", &without);
    let result = call(&s, "user", Some("alice"), "recall_facts", json!({}));
    assert_eq!(result["isError"], json!(true), "{result}");
}

#[test]
fn forgetting_a_person_removes_the_facts_their_agents_remembered() {
    let s = served("agent_facts_forget", MCP);
    for subject in ["alice", "bob"] {
        let result = call(
            &s,
            "user",
            Some(subject),
            "remember_fact",
            remember("customer 42", "payment", "pays by card"),
        );
        structured(&result);
    }
    call(
        &s,
        "user",
        Some("alice"),
        "remember_fact",
        remember("customer 42", "payment", "pays by transfer"),
    );
    let output = Command::new(engine_binary())
        .args([
            "memory",
            "forget",
            "--source",
            "default",
            "--subject",
            "alice",
            "--confirm",
            "alice",
        ])
        .arg("--metadata-dir")
        .arg(s.metadata_dir())
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .output()
        .expect("run donat memory forget");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{printed}");
    // Both of alice's facts, the replaced one included; bob's is kept.
    assert!(printed.contains("Forgot 2 fact(s)."), "{printed}");
    assert!(recalled(&s, "user", "alice", json!({})).is_empty());
    assert_eq!(
        recalled(&s, "user", "bob", json!({})),
        vec![triple("customer 42", "payment", "pays by card")]
    );
}

#[test]
fn two_facts_on_one_topic_at_once_leave_one_live() {
    let s = served("agent_facts_concurrent", MCP);
    let url = format!("{}/mcp", s.base_url());
    for round in 0..5 {
        let barrier = std::sync::Barrier::new(4);
        let answers: Vec<Json> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..4)
                .map(|n| {
                    let (url, barrier) = (&url, &barrier);
                    scope.spawn(move || {
                        let request = reqwest::blocking::Client::new()
                            .post(url)
                            .header("X-Donat-Role", "user")
                            .header("X-Donat-User-Id", "alice")
                            .header("MCP-Protocol-Version", "2025-06-18")
                            .header("Accept", "application/json, text/event-stream")
                            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
                                "name": "remember_fact",
                                "arguments": { "about": "customer 42", "topic": "payment", "fact": format!("answer {round}-{n}") }
                            } }));
                        barrier.wait();
                        request.send().expect("send").json::<Json>().expect("a JSON answer")
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("a call"))
                .collect()
        });
        for answer in answers {
            assert_eq!(answer["result"]["isError"], json!(false), "{answer}");
        }
    }
    assert_eq!(recalled(&s, "user", "alice", json!({})).len(), 1);
    let mut db = postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect");
    let total: i64 = db
        .query_one("SELECT count(*) FROM donat.agent_fact", &[])
        .unwrap()
        .get(0);
    assert_eq!(total, 20, "every fact is kept, all but one closed");
}

/// `context.store_query.retention_days` is how long both kinds of memory are
/// kept, and what the two writing tools tell the agent.
#[test]
fn memory_is_kept_as_many_days_as_the_deployment_declares() {
    let declared = MCP.replace(
        "  store_query:\n    permissions: [user]\n",
        "  store_query:\n    permissions: [user]\n    retention_days: 730\n",
    );
    let s = served("agent_facts_retention", &declared);
    structured(&call(
        &s,
        "user",
        Some("alice"),
        "remember_fact",
        remember("customer 42", "payment", "pays by card"),
    ));
    structured(&call(
        &s,
        "user",
        Some("alice"),
        "store_query",
        json!({ "nl_query": "Which pets are available?",
                "tool": "pets_available", "arguments": { "limit": 5 } }),
    ));
    let mut database =
        postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect to suite db");
    for table in ["agent_fact", "stored_query"] {
        let days: i32 = database
            .query_one(
                &format!(
                    "select round(extract(epoch from expires_at - now()) / 86400)::int \
                     from donat.{table} where subject = 'alice'"
                ),
                &[],
            )
            .unwrap_or_else(|error| panic!("{table}: {error}"))
            .get(0);
        assert_eq!(days, 730, "{table}");
    }
    let (status, listed) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        &as_person("user", Some("alice")),
    );
    assert_eq!(status, 200, "{listed}");
    let tools = listed["result"]["tools"].as_array().expect("tools");
    for name in ["store_query", "remember_fact"] {
        let description = tools
            .iter()
            .find(|tool| tool["name"] == json!(name))
            .and_then(|tool| tool["description"].as_str())
            .unwrap_or_else(|| panic!("{name} is listed"));
        assert!(
            description.contains("expires 730 days"),
            "{name}: {description}"
        );
    }
}
