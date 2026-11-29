//! A column a role reads masked (ADR api-surfaces/029): the mask is computed
//! by Postgres and the raw value never leaves it, and the role can neither
//! filter, sort, pick distinct nor aggregate by the column — each would give
//! the value back one comparison at a time. Another role reads it plainly.

use donat_conformance::{Running, Suite};
use serde_json::{Value as Json, json};

fn suite(name: &str) -> Running {
    let s = Suite::new(name).start();
    s.setup_v1q("mcp/setup.yaml");
    for (role, mask) in [("clerk", "last4"), ("auditor", "hash"), ("guest", "redact")] {
        s.add_select_permission_document(
            "pet",
            role,
            json!({ "columns": ["id", "name", "status"], "filter": {}, "allow_aggregations": true, "masks": { "name": mask, "status": "email_domain" } }),
        );
    }
    s
}

fn query(s: &Running, role: &str, query: &str) -> Json {
    let (status, body) = s.post(
        "/v1/graphql",
        &json!({ "query": query }),
        &[("X-Donat-Role".to_string(), role.to_string())],
    );
    assert_eq!(status, 200, "{body}");
    body
}

#[test]
fn a_masked_column_is_shown_as_its_mask_and_never_as_its_value() {
    let s = suite("column_masks_read");
    let rows = query(
        &s,
        "clerk",
        "{ pet(order_by: {id: asc}) { id name status } }",
    );
    assert_eq!(
        rows["data"]["pet"],
        json!([
            { "id": 1, "name": "••••", "status": "•••" },
            { "id": 2, "name": "••••", "status": "•••" },
            { "id": 3, "name": "••••", "status": "•••" }
        ]),
        "{rows}"
    );
    let rows = query(&s, "auditor", "{ pet(order_by: {id: asc}) { name } }");
    let hashed = rows["data"]["pet"][0]["name"].as_str().unwrap().to_string();
    assert_eq!(hashed.len(), 64, "a SHA-256 hex digest: {rows}");
    assert!(!rows.to_string().contains("Rex"), "{rows}");
    let rows = query(&s, "guest", "{ pet(order_by: {id: asc}) { name } }");
    assert_eq!(rows["data"]["pet"][0]["name"], json!("[redacted]"));
    // A role with no mask reads the value.
    let rows = query(&s, "user", "{ pet(order_by: {id: asc}) { name } }");
    assert_eq!(rows["data"]["pet"][0]["name"], json!("Rex"));
}

#[test]
fn a_masked_column_cannot_be_filtered_sorted_or_aggregated_by() {
    let s = suite("column_masks_probe");
    for probe in [
        "{ pet(where: {name: {_eq: \"Rex\"}}) { id } }",
        "{ pet(where: {name: {_like: \"R%\"}}) { id } }",
        "{ pet(order_by: {name: asc}) { id } }",
        "{ pet(distinct_on: name) { id } }",
        "{ pet_aggregate { aggregate { max { name } } } }",
        "{ pet_aggregate { aggregate { count(columns: name) } } }",
    ] {
        let body = query(&s, "clerk", probe);
        assert!(body.get("errors").is_some(), "{probe} was answered: {body}");
        assert!(!body.to_string().contains("Rex"), "{probe}: {body}");
    }
    // The unmasked id still filters.
    let body = query(&s, "clerk", "{ pet(where: {id: {_eq: 1}}) { id name } }");
    assert_eq!(body["data"]["pet"], json!([{ "id": 1, "name": "••••" }]));
}
