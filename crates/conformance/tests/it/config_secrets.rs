//! Secrets the editors keep (ADR platform/010, spec 022 phase 6): written
//! through the configuration tools, sealed under DONAT_CREDENTIAL_KEY, never
//! returned, and refused for the engine's own settings and for a variable the
//! deployment's environment sets.

use std::time::{SystemTime, UNIX_EPOCH};

use donat_conformance::{Running, Suite};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value as Json, json};

const KEY: &str = "config-secrets-test-key-of-at-least-32-bytes";
// 32 bytes, base64: the deployment's sealing key in these cases.
const CREDENTIAL_KEY: &str = "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=";

fn deployment(name: &str, credential_key: bool) -> Running {
    let mut suite = Suite::new(name)
        .from_current_release()
        .env(
            "DONAT_GRAPHQL_JWT_SECRET",
            &json!({ "type": "HS256", "key": KEY }).to_string(),
        )
        .env("APP_SET_BY_THE_DEPLOYMENT", "from the environment");
    if credential_key {
        suite = suite.env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY);
    }
    let suite = suite.start();
    let output = std::process::Command::new(donat_conformance::engine_binary())
        .args(["config", "init", "--editor", "owner"])
        .env("DONAT_DATABASE_URL", suite.db_url())
        .output()
        .unwrap();
    assert!(output.status.success());
    suite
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

fn call(s: &Running, name: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": name, "arguments": arguments } }),
        &owner(),
    );
    assert_eq!(status, 200, "{response}");
    response["result"].clone()
}

fn db(s: &Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).unwrap()
}

#[test]
fn a_kept_secret_is_sealed_and_never_shown_again() {
    let s = deployment("config_secrets_kept", true);
    let value = "sk_live_do_not_show_me";
    let kept = call(
        &s,
        "config_set_secret",
        json!({ "variable": "APP_STRIPE_KEY", "value": value }),
    );
    assert_eq!(
        kept["structuredContent"],
        json!({ "kept": "APP_STRIPE_KEY" }),
        "{kept}"
    );

    let listed = call(&s, "config_secrets", json!({}));
    let secrets = &listed["structuredContent"]["secrets"];
    assert_eq!(secrets[0]["variable"], json!("APP_STRIPE_KEY"));
    assert_eq!(secrets[0]["updated_by"], json!("ann as owner"));
    assert!(!listed.to_string().contains(value), "{listed}");

    let (sealed, journal): (Vec<u8>, i64) = {
        let mut db = db(&s);
        let sealed = db
            .query_one(
                "SELECT sealed FROM donat_config.secret WHERE variable = 'APP_STRIPE_KEY'",
                &[],
            )
            .unwrap()
            .get(0);
        let journal = db
            .query_one(
                "SELECT count(*) FROM donat_config.journal WHERE action = 'secret_written' AND path = 'APP_STRIPE_KEY'",
                &[],
            )
            .unwrap()
            .get(0);
        (sealed, journal)
    };
    assert!(
        !sealed
            .windows(value.len())
            .any(|window| window == value.as_bytes()),
        "the value is sealed, not stored"
    );
    assert_eq!(journal, 1);

    let deleted = call(
        &s,
        "config_delete_secret",
        json!({ "variable": "APP_STRIPE_KEY" }),
    );
    assert_eq!(deleted["structuredContent"], json!({ "deleted": true }));
    assert_eq!(
        call(&s, "config_secrets", json!({}))["structuredContent"]["secrets"],
        json!([])
    );
}

#[test]
fn what_is_not_the_applications_to_keep_is_refused() {
    let s = deployment("config_secrets_refused", true);
    let refused = |variable: &str| {
        let result = call(
            &s,
            "config_set_secret",
            json!({ "variable": variable, "value": "x" }),
        );
        assert_eq!(result["isError"], json!(true), "{result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    };
    assert!(refused("DONAT_AUTH_SESSION_KEY").contains("engine's own"));
    assert!(refused("APP_SET_BY_THE_DEPLOYMENT").contains("environment sets"));
    assert!(refused("app_lower").contains("not a variable name"));
    let count: i64 = db(&s)
        .query_one("SELECT count(*) FROM donat_config.secret", &[])
        .unwrap()
        .get(0);
    assert_eq!(count, 0);
}

#[test]
fn without_a_sealing_key_no_secret_is_kept() {
    let s = deployment("config_secrets_no_key", false);
    let result = call(
        &s,
        "config_set_secret",
        json!({ "variable": "APP_KEY", "value": "x" }),
    );
    assert_eq!(result["isError"], json!(true), "{result}");
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("no DONAT_CREDENTIAL_KEY"),
        "{result}"
    );
}
