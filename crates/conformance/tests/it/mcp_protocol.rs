//! MCP served in two eras on one endpoint (spec 015, ADR 026).
//!
//! A request that carries the 2026-07-28 per-request `_meta` is served
//! statelessly under 2026-07-28; every other request is served as before, and
//! `initialize` negotiates `2025-11-25` as well as `2025-06-18`. These are
//! Donat-owned cases: what an old-version client gets (unchanged except where
//! stated) and what a new-version client gets.

use donat_conformance::{Running, Suite};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

const MCP: &str = "mcp";

fn user() -> Vec<(String, String)> {
    vec![("X-Donat-Role".to_string(), "user".to_string())]
}

fn with(extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut headers = user();
    headers.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    headers
}

fn suite(name: &str) -> Running {
    let s = Suite::new(name).start();
    s.setup_v1q(&format!("{MCP}/setup.yaml"));
    s
}

fn initialize(s: &Running, version: &str, client_info: Json) -> (u16, Json) {
    s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": version, "capabilities": {}, "clientInfo": client_info }
        }),
        &user(),
    )
}

fn legacy(s: &Running, version: &str, method: &str, params: Json) -> (u16, Json) {
    s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
        &with(&[("MCP-Protocol-Version", version)]),
    )
}

fn server_info() -> Json {
    json!({ "io.modelcontextprotocol/serverInfo": { "name": "donat", "version": env!("CARGO_PKG_VERSION") } })
}

fn error(code: i64, message: &str) -> Json {
    json!({ "code": code, "message": message })
}

// ------------------------------------------------- an old-version client

#[test]
fn initialize_negotiates_the_legacy_versions() {
    let s = suite("mcp_protocol_initialize");
    let info = json!({ "name": "conformance", "version": "0" });
    for (asked, answered) in [
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        ("2024-11-05", "2025-11-25"),
        // A handshake is legacy, whatever version it names.
        ("2026-07-28", "2025-11-25"),
    ] {
        let (status, resp) = initialize(&s, asked, info.clone());
        assert_eq!(status, 200, "{asked}: {resp}");
        assert_eq!(
            resp["result"],
            json!({
                "protocolVersion": answered,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "donat", "version": env!("CARGO_PKG_VERSION") }
            }),
            "{asked}"
        );
    }
    // The members 2025-11-25 added to Implementation are accepted.
    let (status, resp) = initialize(
        &s,
        "2025-11-25",
        json!({
            "name": "conformance", "version": "0",
            "description": "A test client.", "websiteUrl": "https://example.com",
            "icons": [{ "src": "https://example.com/icon.png", "mimeType": "image/png" }]
        }),
    );
    assert_eq!(status, 200, "{resp}");
    assert_eq!(resp["result"]["protocolVersion"], json!("2025-11-25"));
    let (status, resp) = initialize(
        &s,
        "2025-11-25",
        json!({ "name": "conformance", "version": "0", "description": "x".repeat(1025) }),
    );
    assert_eq!(status, 200);
    assert_eq!(resp["error"]["code"], json!(-32602), "{resp}");
}

#[test]
fn a_legacy_client_is_answered_as_before() {
    let s = suite("mcp_protocol_legacy");
    let (_, old) = legacy(&s, "2025-06-18", "tools/list", json!({}));
    assert!(old["result"]["tools"].is_array(), "{old}");
    // 2025-11-25 is served exactly as 2025-06-18: no envelope.
    let (status, newer) = legacy(&s, "2025-11-25", "tools/list", json!({}));
    assert_eq!(status, 200);
    assert_eq!(newer, old);
    assert!(newer["result"].get("resultType").is_none());
    assert!(newer["result"].get("_meta").is_none());
    // An older one is refused as before.
    let (status, resp) = legacy(&s, "2024-11-05", "tools/list", json!({}));
    assert_eq!(
        (status, resp["id"].clone(), resp["error"].clone()),
        (
            400,
            Json::Null,
            error(-32602, "unsupported MCP protocol version")
        )
    );
    // A legacy-shaped request that says 2026-07-28 lost its `_meta`.
    let (status, resp) = legacy(&s, "2026-07-28", "tools/list", json!({}));
    assert_eq!(status, 400, "{resp}");
    assert_eq!(resp["id"], json!(1));
    assert_eq!(
        resp["error"],
        error(
            -32602,
            "missing required _meta field 'io.modelcontextprotocol/protocolVersion'"
        )
    );
    // `_meta` on tools/list is a client's progress token, not an error.
    let (status, resp) = legacy(
        &s,
        "2025-06-18",
        "tools/list",
        json!({ "_meta": { "progressToken": 1 } }),
    );
    assert_eq!(status, 200);
    assert!(resp["result"]["tools"].is_array(), "{resp}");
    // ping answers; server/discover is not a legacy method.
    let (_, resp) = legacy(&s, "2025-06-18", "ping", json!({}));
    assert_eq!(resp["result"], json!({}));
    let (status, resp) = legacy(&s, "2025-06-18", "server/discover", json!({}));
    assert_eq!(
        (status, resp["error"].clone()),
        (200, error(-32601, "method not found"))
    );
    // inputResponses is not a legacy tools/call parameter.
    let (status, resp) = legacy(
        &s,
        "2025-06-18",
        "tools/call",
        json!({ "name": "list_tables", "arguments": {}, "inputResponses": {} }),
    );
    assert_eq!(status, 200);
    assert!(
        resp["error"].is_object() || resp["result"]["isError"] == json!(true),
        "{resp}"
    );
}

// --------------------------------------------------- a new-version client

#[test]
fn server_discover_says_what_the_engine_serves() {
    let s = suite("mcp_protocol_discover");
    let (status, resp, _) = s.post_modern("server/discover", json!({}), &user());
    assert_eq!(status, 200, "{resp}");
    assert_eq!(
        resp["result"],
        json!({
            "resultType": "complete",
            "supportedVersions": ["2026-07-28", "2025-11-25", "2025-06-18"],
            "capabilities": { "tools": {} },
            "_meta": server_info(),
            "ttlMs": 300000,
            "cacheScope": "public"
        })
    );

    // With a `context:` section, the instructions `initialize` gives.
    let s = suite("mcp_protocol_discover_context");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(
            "context:\n  permissions: [user]\n  instructions: Pets are identified by id.\n",
        )
        .expect("mcp.yaml parses"),
    );
    let (_, init) = initialize(&s, "2025-06-18", json!({ "name": "c", "version": "0" }));
    let instructions = init["result"]["instructions"].clone();
    assert!(instructions.is_string(), "{init}");
    let (_, resp, _) = s.post_modern("server/discover", json!({}), &user());
    assert_eq!(resp["result"]["instructions"], instructions);
}

#[test]
fn a_modern_result_is_enveloped_and_tools_list_is_cacheable() {
    let s = suite("mcp_protocol_envelope");
    let (_, legacy_list) = legacy(&s, "2025-06-18", "tools/list", json!({}));
    let (status, resp, _) = s.post_modern("tools/list", json!({}), &user());
    assert_eq!(status, 200, "{resp}");
    let mut expected = legacy_list["result"].clone();
    expected["resultType"] = json!("complete");
    expected["_meta"] = server_info();
    expected["ttlMs"] = json!(300000);
    expected["cacheScope"] = json!("public");
    assert_eq!(resp["result"], expected);

    let call = json!({ "name": "list_tables", "arguments": {} });
    let (_, legacy_call) = legacy(&s, "2025-06-18", "tools/call", call.clone());
    let (status, resp, _) = s.post_modern("tools/call", call.clone(), &user());
    assert_eq!(status, 200, "{resp}");
    let mut expected = legacy_call["result"].clone();
    expected["resultType"] = json!("complete");
    expected["_meta"] = server_info();
    assert_eq!(resp["result"], expected);

    // inputResponses nobody asked for are ignored; requestState was never issued.
    let mut answered = call.clone();
    answered["inputResponses"] = json!({ "x": { "action": "accept" } });
    let (status, resp, _) = s.post_modern("tools/call", answered, &user());
    assert_eq!(status, 200);
    assert_eq!(resp["result"], expected);
    let mut stated = call;
    stated["requestState"] = json!("abc");
    let (status, resp, _) = s.post_modern("tools/call", stated, &user());
    assert_eq!(
        (status, resp["error"].clone()),
        (
            200,
            error(-32602, "'requestState' was not issued by this server")
        )
    );
}

#[test]
fn a_configured_tools_list_is_private_for_a_minute() {
    let s = suite("mcp_protocol_private");
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(
            "table_tools:\n  - table: { schema: public, name: pet }\n    operations:\n      - { operation: query, name: pets, description: Pets., permissions: [user] }\n",
        )
        .expect("mcp.yaml parses"),
    );
    let (status, resp, _) = s.post_modern("tools/list", json!({}), &user());
    assert_eq!(status, 200, "{resp}");
    assert_eq!(resp["result"]["ttlMs"], json!(60000));
    assert_eq!(resp["result"]["cacheScope"], json!("private"));
}

#[test]
fn a_modern_request_is_checked_against_its_headers() {
    let s = suite("mcp_protocol_headers");
    let refused = |headers: &[(&str, &str)], params: Json, method: &str| {
        let (status, resp, _) = s.post_modern(method, params, &with(headers));
        (status, resp["id"].clone(), resp["error"].clone())
    };
    let mismatch = |what: &str| error(-32020, &format!("Header mismatch: {what}"));
    assert_eq!(
        refused(&[("MCP-Protocol-Version", "")], json!({}), "tools/list"),
        (
            400,
            json!(1),
            mismatch("MCP-Protocol-Version header is missing")
        )
    );
    assert_eq!(
        refused(
            &[("MCP-Protocol-Version", "2025-06-18")],
            json!({}),
            "tools/list"
        ),
        (
            400,
            json!(1),
            mismatch("MCP-Protocol-Version header does not match the request body")
        )
    );
    assert_eq!(
        refused(&[("Mcp-Method", "")], json!({}), "tools/list"),
        (400, json!(1), mismatch("Mcp-Method header is missing"))
    );
    assert_eq!(
        refused(&[("Mcp-Method", "tools/call")], json!({}), "tools/list"),
        (
            400,
            json!(1),
            mismatch("Mcp-Method header does not match the request body")
        )
    );
    let call = json!({ "name": "list_tables", "arguments": {} });
    assert_eq!(
        refused(&[("Mcp-Name", "")], call.clone(), "tools/call"),
        (400, json!(1), mismatch("Mcp-Name header is missing"))
    );
    assert_eq!(
        refused(
            &[("Mcp-Name", "describe_table")],
            call.clone(),
            "tools/call"
        ),
        (
            400,
            json!(1),
            mismatch("Mcp-Name header does not match the request body")
        )
    );
    // The Base64 sentinel decodes to the right name.
    let (status, resp, _) = s.post_modern(
        "tools/call",
        call.clone(),
        &with(&[("Mcp-Name", "=?base64?bGlzdF90YWJsZXM=?=")]),
    );
    assert_eq!(status, 200, "{resp}");
    assert_eq!(resp["result"]["resultType"], json!("complete"));

    // A version the engine does not serve, in the header and the body.
    let (status, resp, _) = s.post_modern(
        "tools/list",
        json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2027-01-01" } }),
        &with(&[("MCP-Protocol-Version", "2027-01-01")]),
    );
    assert_eq!(status, 400, "{resp}");
    assert_eq!(
        resp["error"],
        json!({ "code": -32022, "message": "Unsupported protocol version",
                "data": { "supported": ["2026-07-28", "2025-11-25", "2025-06-18"], "requested": "2027-01-01" } })
    );
    // A legacy version in a modern-shaped request is unsupported there.
    let (status, resp, _) = s.post_modern(
        "tools/list",
        json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2025-11-25" } }),
        &with(&[("MCP-Protocol-Version", "2025-11-25")]),
    );
    assert_eq!(
        (status, resp["error"]["code"].clone()),
        (400, json!(-32022))
    );
    assert_eq!(resp["error"]["data"]["requested"], json!("2025-11-25"));

    // Capabilities are required, and checked.
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/list",
        "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
    });
    let (status, resp, _) = s.post_full(
        "/mcp",
        &body,
        &with(&[
            ("MCP-Protocol-Version", "2026-07-28"),
            ("Mcp-Method", "tools/list"),
        ]),
        false,
    );
    assert_eq!(
        (status, resp["error"].clone()),
        (
            400,
            error(
                -32602,
                "missing required _meta field 'io.modelcontextprotocol/clientCapabilities'"
            )
        )
    );
    let (status, resp, _) = s.post_modern(
        "tools/list",
        json!({ "_meta": { "io.modelcontextprotocol/clientCapabilities": { "elicitation": "yes" } } }),
        &user(),
    );
    assert_eq!(
        (status, resp["error"].clone()),
        (
            400,
            error(
                -32602,
                "'io.modelcontextprotocol/clientCapabilities.elicitation' must be an object"
            )
        )
    );
}

#[test]
fn a_modern_client_is_answered_statelessly() {
    let s = suite("mcp_protocol_stateless");
    // Methods 2026-07-28 removed, and unknown ones, are not found.
    for method in ["ping", "subscriptions/listen"] {
        let (status, resp, _) = s.post_modern(method, json!({}), &user());
        assert_eq!(
            (status, resp["error"].clone()),
            (404, error(-32601, "method not found")),
            "{method}"
        );
    }
    // A session id is neither checked nor minted.
    let (status, resp, headers) = s.post_modern(
        "tools/list",
        json!({}),
        &with(&[("Mcp-Session-Id", "not a valid id")]),
    );
    assert_eq!(status, 200, "{resp}");
    assert!(
        headers.iter().all(|(k, _)| k != "mcp-session-id"),
        "{headers:?}"
    );
    // The new headers are protected like the version header.
    let (status, resp, _) = s.post_modern(
        "tools/list",
        json!({}),
        &with(&[("Connection", "Mcp-Method")]),
    );
    assert_eq!(
        (status, resp["error"]["code"].clone()),
        (400, json!(-32600)),
        "{resp}"
    );
    // A notification is accepted, whatever the era.
    let (status, _, _) = s.post_full(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        &with(&[("MCP-Protocol-Version", "2026-07-28")]),
        false,
    );
    assert_eq!(status, 202);
}
