//! Asking the person for an argument their agent left out (spec 017 §5): a
//! published saved query called without a required variable, from a client
//! that can ask its user, is answered `input_required` naming what is
//! missing; the retried call carries the person's answer.

use donat_conformance::{Running, Suite};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

const MCP: &str = "\
tools:
  - name: pets_by_category
    description: List the pets of one category.
    source: { saved_query: { collection: agent, query: PetsByCategory } }
    permissions: [user]
    arguments: { category: The category's name. }
";

fn served(suite: &str) -> Running {
    let s = Suite::new(suite).start();
    s.setup_v1q("mcp/stored_queries/setup.yaml");
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(MCP).expect("mcp.yaml parses"));
    s
}

/// `pets_by_category` in revision 2026-07-28, from a client declaring
/// `capabilities`, with `responses` when there are any.
#[track_caller]
fn call(s: &Running, arguments: Json, capabilities: Json, responses: Option<Json>) -> Json {
    let mut params = json!({
        "name": "pets_by_category",
        "arguments": arguments,
        "_meta": { "io.modelcontextprotocol/clientCapabilities": capabilities }
    });
    if let Some(responses) = responses {
        params["inputResponses"] = responses;
    }
    let (status, response, _) = s.post_modern(
        "tools/call",
        params,
        &[("X-Donat-Role".to_string(), "user".to_string())],
    );
    assert_eq!(status, 200, "{response}");
    response["result"].clone()
}

fn pets(result: &Json) -> Vec<i64> {
    result["structuredContent"]["pet"]
        .as_array()
        .unwrap_or_else(|| panic!("a list of pets: {result}"))
        .iter()
        .map(|pet| pet["id"].as_i64().unwrap())
        .collect()
}

#[test]
fn a_missing_argument_is_asked_of_the_person_when_their_client_can_ask() {
    let s = served("mcp_clarify");
    let form = json!({ "elicitation": { "form": {} } });

    let asked = call(&s, json!({}), form.clone(), None);
    assert_eq!(asked["resultType"], json!("input_required"), "{asked}");
    assert!(asked.get("requestState").is_none());
    let request = &asked["inputRequests"]["arguments"];
    assert_eq!(request["method"], json!("elicitation/create"));
    assert_eq!(
        request["params"]["message"],
        json!("Your agent needs `category` to call pets_by_category.")
    );
    assert_eq!(
        request["params"]["requestedSchema"],
        json!({
            "type": "object",
            "properties": { "category": { "type": "string", "maxLength": 1024, "title": "category", "description": "The category's name." } },
            "required": ["category"]
        })
    );

    // Answered: the call is made with the person's value.
    let answered = call(
        &s,
        json!({}),
        form.clone(),
        Some(json!({ "arguments": { "action": "accept", "content": { "category": "cat" } } })),
    );
    assert_eq!(answered["isError"], json!(false), "{answered}");
    assert_eq!(pets(&answered), vec![2, 3]);

    // An answer without the value is asked again, saying what is needed.
    let again = call(
        &s,
        json!({}),
        form.clone(),
        Some(json!({ "arguments": { "action": "accept", "content": {} } })),
    );
    assert_eq!(again["resultType"], json!("input_required"));
    assert_eq!(
        again["inputRequests"]["arguments"]["params"]["message"],
        json!("`category` is needed. Your agent needs `category` to call pets_by_category.")
    );

    // Declined: nothing is called.
    let declined = call(
        &s,
        json!({}),
        form.clone(),
        Some(json!({ "arguments": { "action": "decline" } })),
    );
    assert_eq!(declined["isError"], json!(false), "{declined}");
    assert_eq!(
        declined["structuredContent"],
        json!({ "arguments": { "status": "not_given", "missing": ["category"] } })
    );
    assert!(
        declined["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Nothing was called: the user did not give `category`."),
        "{declined}"
    );

    // Given by the agent: nothing to ask.
    let given = call(&s, json!({ "category": "dog" }), form, None);
    assert_eq!(pets(&given), vec![1]);
}

#[test]
fn a_client_that_cannot_ask_is_refused_as_before() {
    let s = served("mcp_clarify_cannot_ask");
    let refused = call(&s, json!({}), json!({}), None);
    assert_eq!(refused["resultType"], json!("complete"), "{refused}");
    assert_eq!(refused["isError"], json!(true), "{refused}");
    // A legacy client: refused as before, nothing asked.
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": "pets_by_category", "arguments": {} } }),
        &[("X-Donat-Role".to_string(), "user".to_string())],
    );
    assert_eq!(status, 200);
    assert!(
        response["result"].get("inputRequests").is_none(),
        "{response}"
    );
    assert_eq!(response["result"]["isError"], json!(true), "{response}");
}
