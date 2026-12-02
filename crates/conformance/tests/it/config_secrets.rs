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

#[test]
fn a_database_connected_through_the_tools_is_read_once_published() {
    let s = deployment("config_secrets_source", true);
    // The company's database: another database on the same server.
    let crm = format!("{}_crm", s.db_url().rsplit('/').next().unwrap());
    let server = s.db_url().rsplit_once('/').unwrap().0.to_string();
    let mut admin = db(&s);
    admin
        .execute(&format!("DROP DATABASE IF EXISTS {crm}"), &[])
        .unwrap();
    admin
        .execute(&format!("CREATE DATABASE {crm}"), &[])
        .unwrap();
    let crm_url = format!("{server}/{crm}");
    postgres::Client::connect(&crm_url, postgres::NoTls)
        .unwrap()
        .batch_execute(
            "CREATE TABLE public.accounts (id integer PRIMARY KEY, name text NOT NULL, manager text NOT NULL);
             INSERT INTO public.accounts VALUES (1, 'Acme', 'ann'), (2, 'Globex', 'bob');",
        )
        .unwrap();

    let ok = |result: Json| {
        assert_eq!(result["isError"], json!(false), "{result}");
        result["structuredContent"].clone()
    };
    ok(call(
        &s,
        "config_set_secret",
        json!({ "variable": "APP_CRM_DATABASE_URL", "value": crm_url }),
    ));
    ok(call(
        &s,
        "config_add_source",
        json!({ "name": "crm", "url_variable": "APP_CRM_DATABASE_URL" }),
    ));
    ok(call(
        &s,
        "config_add_table",
        json!({ "source": "crm", "schema": "public", "name": "accounts" }),
    ));
    ok(call(
        &s,
        "config_grant_select",
        json!({ "source": "crm", "table": "accounts", "role": "owner", "columns": ["name"],
                "filter": { "manager": { "_eq": "X-Donat-User-Id" } } }),
    ));
    let tables = ok(call(&s, "config_tables", json!({})));
    assert_eq!(tables["sources"][0]["source"], json!("crm"), "{tables}");
    ok(call(&s, "config_publish", json!({})));

    // The applier reads the address from the kept secret, as serving does.
    let applied = std::process::Command::new(donat_conformance::engine_binary())
        .args(["apply", "--once"])
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .env(
            "DONAT_GRAPHQL_JWT_SECRET",
            json!({ "type": "HS256", "key": KEY }).to_string(),
        )
        .env("DONAT_CREDENTIAL_KEY", CREDENTIAL_KEY)
        .env_remove("DONAT_METADATA_DIR")
        .env_remove("DONAT_CONFIG_SOURCE")
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    );
    assert!(said.contains("release 2 applied"), "{said}");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let served = loop {
        let (_, response) = s.post(
            "/v1/graphql",
            &json!({ "query": "{ accounts { name } }" }),
            &owner(),
        );
        if response["data"].is_object() || std::time::Instant::now() > deadline {
            break response;
        }
        // gate:timing polls the engine for the swap the applier announced
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    assert_eq!(
        served,
        json!({ "data": { "accounts": [{ "name": "Acme" }] } })
    );
    let _ = admin.execute(&format!("DROP DATABASE IF EXISTS {crm} WITH (FORCE)"), &[]);
}
