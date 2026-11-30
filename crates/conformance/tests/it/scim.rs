//! SCIM 2.0 over the users table (ADR api-surfaces/032): an identity
//! provider creates, reads, changes and removes people through `/scim/v2`,
//! as the one role `scim.yaml` names and under that role's permissions on
//! `donat.auth_user`.

use donat_conformance::{Running, Suite};
use serde_json::{Value as Json, json};

fn served(suite: &str) -> Running {
    let s = Suite::new(suite).start();
    s.setup_v1q("scim/setup.yaml");
    s.set_scim(json!({ "role": "provisioner", "default_role": "employee" }));
    s
}

/// One SCIM request as `role` (none: no session at all): status, the
/// `Content-Type`, the `Location`, and the body (null when there is none).
fn scim(
    s: &Running,
    method: &str,
    path: &str,
    role: Option<&str>,
    body: Option<Json>,
) -> (u16, String, String, Json) {
    let client = reqwest::blocking::Client::new();
    let url = format!("{}/scim/v2{path}", s.base_url());
    let mut request = client.request(method.parse().expect("a method"), url);
    if let Some(role) = role {
        request = request
            .header("X-Donat-Role", role)
            .header("X-Donat-User-Id", "scim-client");
    }
    if let Some(body) = body {
        request = request
            .header("Content-Type", "application/scim+json")
            .body(body.to_string());
    }
    let response = request.send().expect("send");
    let status = response.status().as_u16();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string()
    };
    let (content_type, location) = (header("content-type"), header("location"));
    let text = response.text().expect("a body");
    let body = if text.is_empty() {
        Json::Null
    } else {
        serde_json::from_str(&text).expect("JSON")
    };
    (status, content_type, location, body)
}

fn provider(s: &Running, method: &str, path: &str, body: Option<Json>) -> (u16, Json) {
    let (status, _, _, body) = scim(s, method, path, Some("provisioner"), body);
    (status, body)
}

/// The row the engine keeps for `email`: alias, role, blocked.
fn row(s: &Running, email: &str) -> Option<(Option<String>, Option<String>, bool)> {
    let mut db = postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect");
    db.query_opt(
        "SELECT user_alias, user_role, blocked FROM donat.auth_user WHERE user_email = $1",
        &[&email],
    )
    .expect("read the person")
    .map(|row| (row.get(0), row.get(1), row.get(2)))
}

#[test]
fn a_provider_creates_finds_changes_and_removes_a_person() {
    let s = served("scim_users");

    let (status, content_type, location, ada) = scim(
        &s,
        "POST",
        "/Users",
        Some("provisioner"),
        Some(json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:User"],
            "userName": "Ada@Example.com",
            "name": { "givenName": "Ada", "familyName": "Lovelace" },
            "emails": [{ "value": "Ada@Example.com", "primary": true }],
            "active": true,
            "externalId": "00u1"
        })),
    );
    assert_eq!(status, 201, "{ada}");
    assert_eq!(content_type, "application/scim+json");
    let id = ada["id"].as_str().expect("an id").to_string();
    assert_eq!(location, format!("/scim/v2/Users/{id}"));
    assert_eq!(ada["userName"], json!("ada@example.com"));
    assert_eq!(ada["displayName"], json!("Ada Lovelace"));
    assert_eq!(ada["active"], json!(true));
    assert_eq!(
        ada["roles"],
        json!([{ "value": "employee", "primary": true }])
    );
    assert_eq!(ada["meta"]["resourceType"], json!("User"));
    assert_eq!(
        row(&s, "ada@example.com"),
        Some((
            Some("Ada Lovelace".to_string()),
            Some("employee".to_string()),
            false
        ))
    );

    // The same address again is a conflict, and nothing is written.
    let (status, conflict) = provider(
        &s,
        "POST",
        "/Users",
        Some(json!({ "userName": "ADA@example.com" })),
    );
    assert_eq!(status, 409, "{conflict}");
    assert_eq!(conflict["scimType"], json!("uniqueness"));
    assert_eq!(conflict["status"], json!("409"));

    // Found by address, whatever its case, and by id.
    let (status, found) = provider(
        &s,
        "GET",
        "/Users?filter=userName%20eq%20%22ADA%40example.com%22",
        None,
    );
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["totalResults"], json!(1));
    assert_eq!(found["Resources"][0]["id"], json!(id));
    let (status, none) = provider(
        &s,
        "GET",
        "/Users?filter=userName%20eq%20%22nobody%40example.com%22",
        None,
    );
    assert_eq!(
        (
            status,
            none["totalResults"].clone(),
            none["Resources"].clone()
        ),
        (200, json!(0), json!([]))
    );
    let (status, one) = provider(&s, "GET", &format!("/Users/{id}"), None);
    assert_eq!(
        (status, one["userName"].clone()),
        (200, json!("ada@example.com"))
    );

    // Deactivated the way one provider sends it: the row is blocked.
    let (status, off) = provider(
        &s,
        "PATCH",
        &format!("/Users/{id}"),
        Some(json!({
            "schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
            "Operations": [{ "op": "Replace", "path": "active", "value": "False" }]
        })),
    );
    assert_eq!(status, 200, "{off}");
    assert_eq!(off["active"], json!(false));
    assert_eq!(row(&s, "ada@example.com").map(|row| row.2), Some(true));

    // Replaced whole: a new address, no display name, active again.
    let (status, replaced) = provider(
        &s,
        "PUT",
        &format!("/Users/{id}"),
        Some(json!({ "userName": "ada@lovelace.org", "active": true })),
    );
    assert_eq!(status, 200, "{replaced}");
    assert_eq!(replaced["userName"], json!("ada@lovelace.org"));
    assert!(replaced.get("displayName").is_none(), "{replaced}");
    assert_eq!(
        row(&s, "ada@lovelace.org"),
        Some((None, Some("employee".to_string()), false))
    );

    // Removed: gone, and asked for again it is not found.
    let (status, gone) = provider(&s, "DELETE", &format!("/Users/{id}"), None);
    assert_eq!((status, gone), (204, Json::Null));
    assert_eq!(row(&s, "ada@lovelace.org"), None);
    let (status, missing) = provider(&s, "GET", &format!("/Users/{id}"), None);
    assert_eq!(status, 404, "{missing}");
    assert_eq!(
        missing["schemas"],
        json!(["urn:ietf:params:scim:api:messages:2.0:Error"])
    );
    let (status, _) = provider(&s, "DELETE", &format!("/Users/{id}"), None);
    assert_eq!(status, 404);
}

#[test]
fn scim_is_answered_to_the_declared_role_only() {
    let s = served("scim_refusals");
    // The discovery documents hold nothing about anybody.
    let (status, _, _, config) = scim(&s, "GET", "/ServiceProviderConfig", None, None);
    assert_eq!(status, 200, "{config}");
    assert_eq!(config["patch"]["supported"], json!(true));
    assert_eq!(config["bulk"]["supported"], json!(false));
    assert_eq!(config["changePassword"]["supported"], json!(false));

    // Another role that reads the same table is still not the provider.
    let (status, _, _, refused) = scim(&s, "GET", "/Users", Some("operator"), None);
    assert_eq!(status, 403, "{refused}");
    assert_eq!(
        refused["detail"],
        json!("SCIM is answered to the role `provisioner` only")
    );

    // Passwords are never set here, and filters are equalities.
    let (status, password) = provider(
        &s,
        "POST",
        "/Users",
        Some(json!({ "userName": "x@y.org", "password": "secret" })),
    );
    assert_eq!(
        (status, password["scimType"].clone()),
        (400, json!("invalidValue"))
    );
    assert_eq!(row(&s, "x@y.org"), None);
    let (status, filter) = provider(&s, "GET", "/Users?filter=userName%20co%20%22a%22", None);
    assert_eq!(
        (status, filter["scimType"].clone()),
        (400, json!("invalidFilter"))
    );
    let (status, _) = provider(&s, "GET", "/Groups", None);
    assert_eq!(status, 404);
}

#[test]
fn scim_is_not_served_without_its_declaration() {
    let s = Suite::new("scim_absent").start();
    s.setup_v1q("scim/setup.yaml");
    let (status, _, _, body) = scim(&s, "GET", "/Users", Some("provisioner"), None);
    assert_eq!(status, 404, "{body}");
}

#[test]
fn what_providers_send_is_read_as_they_mean_it() {
    let s = served("scim_providers");
    let mut db = postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect");
    // A row the operator wrote in mixed case, with a single sign-on id that
    // has to be percent-encoded in a path.
    db.batch_execute(
        "INSERT INTO donat.auth_user (user_id, user_email, user_alias) \
         VALUES ('google-oauth2|42', 'Mixed.Case@Example.com', 'Mixed')",
    )
    .expect("seed a person");

    // Found whatever the case, and a new one with that address is a conflict.
    let (status, found) = provider(
        &s,
        "GET",
        "/Users?filter=userName%20eq%20%22mixed.case%40example.com%22",
        None,
    );
    assert_eq!(
        (status, found["totalResults"].clone()),
        (200, json!(1)),
        "{found}"
    );
    assert_eq!(
        found["Resources"][0]["meta"]["location"],
        json!("/scim/v2/Users/google-oauth2%7C42")
    );
    let (status, _) = provider(
        &s,
        "POST",
        "/Users",
        Some(json!({ "userName": "MIXED.case@example.com" })),
    );
    assert_eq!(status, 409);

    // The encoded id reaches the row.
    let (status, one) = provider(&s, "GET", "/Users/google-oauth2%7C42", None);
    assert_eq!(
        (status, one["displayName"].clone()),
        (200, json!("Mixed")),
        "{one}"
    );

    // A mail beside the sign-in name does not re-address the person, and a
    // schema-prefixed path is the attribute it names.
    let (status, patched) = provider(
        &s,
        "PATCH",
        "/Users/google-oauth2%7C42",
        Some(json!({ "Operations": [
            { "op": "replace", "path": "emails[type eq \"work\"].value", "value": "someone.else@example.com" },
            { "op": "replace", "path": "urn:ietf:params:scim:schemas:core:2.0:User:active", "value": false }
        ] })),
    );
    assert_eq!(status, 200, "{patched}");
    assert_eq!(patched["userName"], json!("Mixed.Case@Example.com"));
    assert_eq!(patched["active"], json!(false));

    // A replacement that leaves `active` out does not unblock anybody.
    let (status, replaced) = provider(
        &s,
        "PUT",
        "/Users/google-oauth2%7C42",
        Some(json!({ "userName": "mixed.case@example.com", "displayName": "Mixed Case" })),
    );
    assert_eq!(
        (status, replaced["active"].clone()),
        (200, json!(false)),
        "{replaced}"
    );

    // An address the table would refuse is a bad value, not a refusal of the role.
    let (status, bad) = provider(
        &s,
        "POST",
        "/Users",
        Some(json!({ "userName": "a@b@c.org" })),
    );
    assert_eq!(
        (status, bad["scimType"].clone()),
        (400, json!("invalidValue")),
        "{bad}"
    );

    // Without a session: 401, and how to authenticate.
    let response = reqwest::blocking::Client::new()
        .get(format!("{}/scim/v2/Users", s.base_url()))
        .send()
        .expect("send");
    assert_eq!(response.status().as_u16(), 401);
    assert_eq!(
        response
            .headers()
            .get("www-authenticate")
            .and_then(|v| v.to_str().ok()),
        Some("Bearer")
    );
    let (status, _, _, schema) = scim(
        &s,
        "GET",
        "/Schemas/urn:ietf:params:scim:schemas:core:2.0:User",
        None,
        None,
    );
    assert_eq!((status, schema["name"].clone()), (200, json!("User")));
}

#[test]
fn every_provisioning_call_is_journalled() {
    let s = Suite::new("scim_journal").start();
    s.setup_v1q("scim/setup.yaml");
    s.set_scim(json!({ "role": "provisioner" }));
    s.set_mcp_metadata(
        serde_yaml::from_str::<donat_metadata::McpMetadata>(
            "journal:\n  permissions:\n    - { role: operator, rows: shared }\n",
        )
        .expect("mcp.yaml parses"),
    );
    // Listening before the first call, so no write is missed.
    let mut watch = Watch::new(&s);
    let (status, _) = provider(
        &s,
        "POST",
        "/Users",
        Some(json!({ "userName": "ada@example.com" })),
    );
    assert_eq!(status, 201);
    let (status, _) = provider(&s, "GET", "/Users/nobody", None);
    assert_eq!(status, 404);

    // The journal is written in batches: wait on its writes, not the clock.
    let rows = watch.journalled(2);
    let scim: Vec<_> = rows
        .iter()
        .filter(|row| row.1.starts_with("scim "))
        .cloned()
        .collect();
    assert_eq!(
        scim,
        vec![
            (
                "rest".to_string(),
                "scim POST /Users".to_string(),
                "provisioner".to_string(),
                "ok".to_string()
            ),
            (
                "rest".to_string(),
                "scim GET /Users/{id}".to_string(),
                "provisioner".to_string(),
                "refused".to_string()
            ),
        ],
        "{rows:?}"
    );
}

/// The journal, woken by each statement that writes to it (the way the
/// journal's own suite waits).
pub(crate) struct Watch {
    db: postgres::Client,
}

pub(crate) type Row = (String, String, String, String);

impl Watch {
    pub(crate) fn new(s: &Running) -> Self {
        let mut db = postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect");
        db.batch_execute(
            "CREATE OR REPLACE FUNCTION public.scim_call_log_changed() RETURNS trigger
             LANGUAGE plpgsql AS $$
             BEGIN
               PERFORM pg_notify('scim_call_log_changed', '');
               RETURN NULL;
             END $$;
             DROP TRIGGER IF EXISTS scim_call_log_changed ON donat.call_log;
             CREATE TRIGGER scim_call_log_changed AFTER INSERT ON donat.call_log
               FOR EACH STATEMENT EXECUTE FUNCTION public.scim_call_log_changed();
             LISTEN scim_call_log_changed;",
        )
        .expect("listen to the journal");
        Self { db }
    }

    /// Every journalled call, once there are at least `count`.
    #[track_caller]
    pub(crate) fn journalled(&mut self, count: usize) -> Vec<Row> {
        use postgres::fallible_iterator::FallibleIterator;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let rows: Vec<Row> = self
                .db
                .query(
                    "SELECT surface, operation, role, status FROM donat.call_log ORDER BY started_at, id",
                    &[],
                )
                .expect("read the journal")
                .iter()
                .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3)))
                .collect();
            if rows.len() >= count {
                return rows;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!left.is_zero(), "the journal holds {rows:?}");
            // A write between the read above and this wait has notified already.
            let _ = self.db.notifications().timeout_iter(left).next();
        }
    }
}
