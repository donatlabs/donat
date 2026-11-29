//! Skills served per role over MCP (spec 016, ADR 027).
//!
//! A deployment declares playbooks as Agent Skills under
//! `knowledge/skills/<name>/`. Each role is served the skills that name it and
//! whose tools it is published: through `list_skills` and `read_skill_file` in
//! every protocol era, and through MCP's Skills extension (`skills/list`,
//! `skills/get`, `resources/*` over `skill://`) on 2026-07-28 requests.

use donat_conformance::{Running, Suite};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

const MCP: &str = "\
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - { operation: query, name: pets, description: Search pets., permissions: [user] }
context:
  permissions: [user, viewer]
";

const FIND_A_PET: &str = "---
name: find-a-pet
description: Find a pet a customer asks about, by name or by status.
metadata:
  donat-roles: user
  donat-tools: pets
---
# Finding a pet

1. Search with `pets`, filtering on the `name` column.
2. See [how statuses read](references/statuses.md).
";

const STATUSES: &str = "available, pending or sold.\n";

const READ_THE_RULES: &str = "---
name: read-the-rules
description: Before answering anything about the shop, read its rules.
metadata:
  donat-roles: user viewer
  donat-tools: get_instructions
---
Call `get_instructions` first, and follow what it says.
";

fn served(name: &str) -> Running {
    let s = Suite::new(name).start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(MCP).expect("mcp.yaml parses"));
    s.add_knowledge_file("skills/find-a-pet/SKILL.md", FIND_A_PET);
    s.add_knowledge_file("skills/find-a-pet/references/statuses.md", STATUSES);
    s.add_knowledge_file("skills/read-the-rules/SKILL.md", READ_THE_RULES);
    s
}

fn as_role(role: &str) -> Vec<(String, String)> {
    vec![("X-Donat-Role".to_string(), role.to_string())]
}

fn legacy(s: &Running, role: &str, method: &str, params: Json) -> (u16, Json) {
    s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
        &as_role(role),
    )
}

fn call(s: &Running, role: &str, tool: &str, arguments: Json) -> Json {
    let (status, resp) = legacy(
        s,
        role,
        "tools/call",
        json!({ "name": tool, "arguments": arguments }),
    );
    assert_eq!(status, 200, "{resp}");
    resp["result"].clone()
}

fn digest(text: &str) -> String {
    let hash = Sha256::digest(text.as_bytes());
    format!(
        "sha256:{}",
        hash.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )
}

fn tool_names(s: &Running, role: &str) -> Vec<String> {
    let (_, resp) = legacy(s, role, "tools/list", json!({}));
    resp["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn each_role_is_served_the_skills_that_name_it_through_the_tools() {
    let s = served("mcp_skills_tools");
    for role in ["user", "viewer"] {
        let names = tool_names(&s, role);
        let at = |name: &str| {
            names
                .iter()
                .position(|n| n == name)
                .unwrap_or_else(|| panic!("{role}: {name} in {names:?}"))
        };
        assert!(at("get_context") < at("list_skills") && at("list_skills") < at("read_skill_file"));
    }

    let listed = call(&s, "user", "list_skills", json!({}));
    assert_eq!(listed["isError"], json!(false), "{listed}");
    assert_eq!(
        listed["structuredContent"],
        json!({ "skills": [
            { "uri": "skill://find-a-pet/SKILL.md", "name": "find-a-pet",
              "description": "Find a pet a customer asks about, by name or by status.",
              "files": 2, "bytes": FIND_A_PET.len() + STATUSES.len() },
            { "uri": "skill://read-the-rules/SKILL.md", "name": "read-the-rules",
              "description": "Before answering anything about the shop, read its rules.",
              "files": 1, "bytes": READ_THE_RULES.len() }
        ] })
    );
    let listed = call(&s, "viewer", "list_skills", json!({}));
    let names: Vec<&str> = listed["structuredContent"]["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|skill| skill["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["read-the-rules"]);

    let read = call(
        &s,
        "user",
        "read_skill_file",
        json!({ "uri": "skill://find-a-pet/SKILL.md" }),
    );
    assert_eq!(
        read["structuredContent"],
        json!({
            "uri": "skill://find-a-pet/SKILL.md", "mimeType": "text/markdown",
            "size": FIND_A_PET.len(), "digest": digest(FIND_A_PET), "text": FIND_A_PET,
            "files": [
                { "uri": "skill://find-a-pet/SKILL.md", "size": FIND_A_PET.len() },
                { "uri": "skill://find-a-pet/references/statuses.md", "size": STATUSES.len() }
            ]
        })
    );
    let read = call(
        &s,
        "user",
        "read_skill_file",
        json!({ "uri": "skill://find-a-pet/references/statuses.md" }),
    );
    assert_eq!(read["structuredContent"]["text"], json!(STATUSES));
    assert!(read["structuredContent"].get("files").is_none());

    // A skill not served to the role, and one that does not exist, are
    // refused alike.
    for uri in ["skill://find-a-pet/SKILL.md", "skill://no-such/SKILL.md"] {
        let refused = call(&s, "viewer", "read_skill_file", json!({ "uri": uri }));
        assert_eq!(refused["isError"], json!(true), "{refused}");
        assert_eq!(
            refused["content"][0]["text"],
            json!(format!("no skill file is served at `{uri}`"))
        );
    }
}

#[test]
fn a_modern_client_gets_skills_through_the_extension() {
    let s = served("mcp_skills_extension");
    let (status, resp, _) = s.post_modern("server/discover", json!({}), &as_role("user"));
    assert_eq!(status, 200, "{resp}");
    assert_eq!(
        resp["result"]["capabilities"],
        json!({ "tools": {}, "resources": {}, "extensions": { "io.modelcontextprotocol/skills": {} } })
    );

    let (status, resp, _) = s.post_modern("skills/list", json!({}), &as_role("user"));
    assert_eq!(status, 200, "{resp}");
    let first = &resp["result"]["skills"][0];
    assert_eq!(first["uri"], json!("skill://find-a-pet/SKILL.md"));
    assert_eq!(first["frontmatter"]["name"], json!("find-a-pet"));
    assert_eq!(
        first["frontmatter"]["metadata"]["donat-roles"],
        json!("user")
    );
    assert_eq!(
        first["resources"],
        json!([
            { "uri": "skill://find-a-pet/SKILL.md", "digest": digest(FIND_A_PET), "size": FIND_A_PET.len() },
            { "uri": "skill://find-a-pet/references/statuses.md", "digest": digest(STATUSES), "size": STATUSES.len() }
        ])
    );
    assert_eq!(resp["result"]["cacheScope"], json!("private"));
    assert_eq!(resp["result"]["ttlMs"], json!(300000));
    assert_eq!(resp["result"]["resultType"], json!("complete"));

    let (_, resp, _) = s.post_modern("skills/list", json!({}), &as_role("viewer"));
    assert_eq!(resp["result"]["skills"].as_array().unwrap().len(), 1);

    let (_, resp, _) = s.post_modern(
        "skills/get",
        json!({ "uri": "skill://find-a-pet/SKILL.md" }),
        &as_role("viewer"),
    );
    assert_eq!(
        resp["error"],
        json!({ "code": -32602, "message": "No skill is served at skill://find-a-pet/SKILL.md" })
    );
    let (_, resp, _) = s.post_modern(
        "skills/get",
        json!({ "uri": "skill://find-a-pet/SKILL.md" }),
        &as_role("user"),
    );
    assert_eq!(
        resp["result"]["skill"]["uri"],
        json!("skill://find-a-pet/SKILL.md")
    );

    let (status, resp, _) = s.post_modern(
        "resources/read",
        json!({ "uri": "skill://find-a-pet/references/statuses.md" }),
        &as_role("user"),
    );
    assert_eq!(status, 200, "{resp}");
    assert_eq!(
        resp["result"]["contents"],
        json!([{ "uri": "skill://find-a-pet/references/statuses.md", "mimeType": "text/markdown", "text": STATUSES }])
    );
    let (_, resp, _) = s.post_modern("resources/list", json!({}), &as_role("viewer"));
    assert_eq!(
        resp["result"]["resources"],
        json!([{ "uri": "skill://read-the-rules/SKILL.md", "name": "read-the-rules", "mimeType": "text/markdown",
                 "size": READ_THE_RULES.len(), "description": "Before answering anything about the shop, read its rules." }])
    );
    let (_, resp, _) = s.post_modern("resources/templates/list", json!({}), &as_role("viewer"));
    assert_eq!(resp["result"]["resourceTemplates"], json!([]));

    // A legacy client has no extension: the methods are not found.
    let (status, resp) = legacy(&s, "user", "skills/list", json!({}));
    assert_eq!(
        (status, resp["error"]["code"].clone()),
        (200, json!(-32601))
    );
}

#[test]
fn a_deployment_without_skills_lists_what_it_listed_before() {
    let s = Suite::new("mcp_skills_none").start();
    s.setup_v1q("mcp/setup.yaml");
    s.set_mcp_metadata(serde_yaml::from_str::<McpMetadata>(MCP).expect("mcp.yaml parses"));
    let names = tool_names(&s, "user");
    assert!(
        !names
            .iter()
            .any(|name| name == "list_skills" || name == "read_skill_file"),
        "{names:?}"
    );
    let (_, resp, _) = s.post_modern("server/discover", json!({}), &as_role("user"));
    assert_eq!(resp["result"]["capabilities"], json!({ "tools": {} }));
}
