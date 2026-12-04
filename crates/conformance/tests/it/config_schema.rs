//! The declared schema (ADR platform/010, spec 022 phase 4): an editor's
//! agent creates a table and adds columns through the configuration tools,
//! with no SQL migration; the applier creates them when the release is
//! published, and refuses every change that is not additive with the reason.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use donat_conformance::{Running, Suite};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value as Json, json};

const KEY: &str = "config-schema-test-key-of-at-least-32-bytes";

fn jwt_secret() -> String {
    json!({ "type": "HS256", "key": KEY }).to_string()
}

/// A deployment serving its first release, `owner` its editor, with a table
/// of pets in its database that the release does not track yet.
fn deployment(name: &str) -> Running {
    let suite = Suite::new(name)
        .from_current_release()
        .env("DONAT_GRAPHQL_JWT_SECRET", &jwt_secret())
        .start();
    let output = std::process::Command::new(donat_conformance::engine_binary())
        .args(["config", "init", "--editor", "owner"])
        .env("DONAT_DATABASE_URL", suite.db_url())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    db(&suite)
        .batch_execute(
            "CREATE TABLE public.pets (id serial PRIMARY KEY, name text NOT NULL, owner text NOT NULL);
             INSERT INTO public.pets (name, owner) VALUES ('Rex', 'bob'), ('Tom', 'eve');",
        )
        .unwrap();
    suite
}

fn db(s: &Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).unwrap()
}

fn person(subject: &str, role: &str) -> Vec<(String, String)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let claims = json!({
        "sub": subject, "iat": now, "exp": now + 3600,
        "https://donat.io/jwt/claims": {
            "x-donat-allowed-roles": [role],
            "x-donat-default-role": role,
            "x-donat-user-id": subject,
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

#[track_caller]
fn call(s: &Running, headers: &[(String, String)], name: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                 "params": { "name": name, "arguments": arguments } }),
        headers,
    );
    assert_eq!(status, 200, "{response}");
    response["result"].clone()
}

#[track_caller]
fn answered(result: Json) -> Json {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"].clone()
}

/// Run the applier once, as a deployment runs it beside `serve`.
fn apply(s: &Running) -> String {
    let output = std::process::Command::new(donat_conformance::engine_binary())
        .args(["apply", "--once"])
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_DATABASE_URL", s.db_url())
        .env("DONAT_GRAPHQL_JWT_SECRET", jwt_secret())
        .env_remove("DONAT_METADATA_DIR")
        .env_remove("DONAT_CONFIG_SOURCE")
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{said}");
    said
}

fn release(s: &Running, owner: &[(String, String)], number: i64) -> Json {
    let releases = answered(call(s, owner, "config_releases", json!({})));
    releases["releases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|release| release["number"] == json!(number))
        .cloned()
        .unwrap_or_else(|| panic!("no release {number}: {releases}"))
}

fn columns_of(s: &Running, table: &str) -> Vec<(String, String, String)> {
    db(s)
        .query(
            "SELECT column_name, data_type, is_nullable FROM information_schema.columns
              WHERE table_schema = 'public' AND table_name = $1 ORDER BY ordinal_position",
            &[&table],
        )
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect()
}

fn orders(s: &Running, owner: &[(String, String)]) {
    answered(call(
        s,
        owner,
        "config_create_table",
        json!({
            "source": "default", "schema": "public", "name": "orders",
            "columns": [
                { "name": "id", "type": "bigint", "generated": "identity" },
                { "name": "owner", "type": "text", "required": true },
                { "name": "total", "type": "numeric(10,2)", "required": true, "default": 0 },
                { "name": "placed_at", "type": "timestamptz", "default": { "function": "now" } }
            ],
            "primary_key": ["id"]
        }),
    ));
    answered(call(
        s,
        owner,
        "config_grant_select",
        json!({ "source": "default", "table": "orders", "role": "customer", "columns": ["id", "total"],
                "filter": { "owner": { "_eq": "X-Donat-User-Id" } } }),
    ));
}

fn customer_orders(s: &Running) -> Json {
    let (_, response) = s.post(
        "/v1/graphql",
        &json!({ "query": "{ orders { total } }" }),
        &person("bob", "customer"),
    );
    response
}

fn until(s: &Running, served: impl Fn(&Json) -> bool) -> Json {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let response = customer_orders(s);
        if served(&response) || Instant::now() > deadline {
            return response;
        }
        // gate:timing polls the engine for the swap the applier announced
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_table_created_through_the_tools_exists_and_is_served_once_published() {
    let s = deployment("config_schema_create");
    let owner = person("ann", "owner");
    orders(&s, &owner);
    assert!(
        columns_of(&s, "orders").is_empty(),
        "nothing is created before publishing"
    );
    answered(call(&s, &owner, "config_publish", json!({})));
    let said = apply(&s);
    assert!(
        said.contains("CREATE TABLE \"public\".\"orders\""),
        "{said}"
    );
    assert_eq!(release(&s, &owner, 2)["current"], json!(true));
    assert_eq!(
        columns_of(&s, "orders"),
        [
            ("id".into(), "bigint".into(), "NO".into()),
            ("owner".into(), "text".into(), "NO".into()),
            ("total".into(), "numeric".into(), "NO".into()),
            (
                "placed_at".into(),
                "timestamp with time zone".into(),
                "YES".into()
            ),
        ]
    );
    db(&s)
        .batch_execute("INSERT INTO public.orders (owner, total) VALUES ('bob', 12.50), ('eve', 3)")
        .unwrap();
    let served = until(&s, |response| response["data"].is_object());
    assert_eq!(served, json!({ "data": { "orders": [{ "total": 12.5 }] } }));

    // A column added later is added, and the rows keep theirs.
    answered(call(
        &s,
        &owner,
        "config_add_column",
        json!({ "source": "default", "table": "orders",
                "column": { "name": "note", "type": "text" } }),
    ));
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    assert_eq!(release(&s, &owner, 3)["current"], json!(true));
    assert_eq!(columns_of(&s, "orders").len(), 5);
    let kept: i64 = db(&s)
        .query_one("SELECT count(*) FROM public.orders", &[])
        .unwrap()
        .get(0);
    assert_eq!(kept, 2);
}

#[test]
fn a_change_that_is_not_additive_is_refused_with_the_reason() {
    let s = deployment("config_schema_refused");
    let owner = person("ann", "owner");
    // pets exists in the database with an integer id; declaring it owned with
    // a smallint id narrows it, which could lose values.
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "databases/default/tables/public_pets.yaml",
                "content": "table: { schema: public, name: pets }\ncolumns:\n  - { name: id, type: smallint }\n  - { name: name, type: text, required: true }\n  - { name: owner, type: text, required: true }\n" }),
    ));
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "databases/default/tables/tables.yaml",
                "content": "- \"!include public_pets.yaml\"\n" }),
    ));
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    let refused = release(&s, &owner, 2);
    assert_eq!(refused["state"], json!("refused"));
    let outcome = refused["outcome"].as_str().unwrap();
    assert!(
        outcome.contains("column `id` is integer in the database and declared smallint"),
        "{outcome}"
    );
    assert_eq!(
        columns_of(&s, "pets")[0],
        ("id".into(), "integer".into(), "NO".into())
    );
}

#[test]
fn a_required_column_without_a_default_is_refused_over_existing_rows() {
    let s = deployment("config_schema_required");
    let owner = person("ann", "owner");
    orders(&s, &owner);
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    answered(call(
        &s,
        &owner,
        "config_add_column",
        json!({ "source": "default", "table": "orders",
                "column": { "name": "currency", "type": "text", "required": true } }),
    ));
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    let refused = release(&s, &owner, 3);
    assert_eq!(refused["state"], json!("refused"));
    assert!(
        refused["outcome"]
            .as_str()
            .unwrap()
            .contains("added as required with no default"),
        "{refused}"
    );
    assert_eq!(columns_of(&s, "orders").len(), 4, "nothing was added");
}

#[test]
fn a_release_from_before_a_column_was_added_is_published_again() {
    let s = deployment("config_schema_undo");
    let owner = person("ann", "owner");
    orders(&s, &owner);
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    answered(call(
        &s,
        &owner,
        "config_add_column",
        json!({ "source": "default", "table": "orders",
                "column": { "name": "note", "type": "text" } }),
    ));
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    assert_eq!(release(&s, &owner, 3)["current"], json!(true));

    // Release 2 does not declare `note`; the column is left alone, and the
    // release checks and is served again.
    answered(call(
        &s,
        &owner,
        "config_republish",
        json!({ "release": 2 }),
    ));
    apply(&s);
    let again = release(&s, &owner, 4);
    assert_eq!(
        (again["state"].clone(), again["current"].clone()),
        (json!("applied"), json!(true)),
        "{again}"
    );
    assert_eq!(columns_of(&s, "orders").len(), 5, "nothing was dropped");
}

fn constraints_of(s: &Running, table: &str) -> Vec<String> {
    db(s)
        .query(
            "SELECT conname::text FROM pg_constraint WHERE conrelid = ('public.' || $1)::regclass
             UNION SELECT indexname::text FROM pg_indexes WHERE schemaname = 'public' AND tablename = $1
             ORDER BY 1",
            &[&table],
        )
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

#[test]
fn unique_keys_foreign_keys_and_indexes_are_created_and_hold() {
    let s = deployment("config_schema_keys");
    let owner = person("ann", "owner");
    answered(call(
        &s,
        &owner,
        "config_create_table",
        json!({
            "source": "default", "schema": "public", "name": "owners",
            "columns": [
                { "name": "id", "type": "bigint", "generated": "identity" },
                { "name": "email", "type": "text", "required": true, "unique": true }
            ],
            "primary_key": ["id"]
        }),
    ));
    answered(call(
        &s,
        &owner,
        "config_create_table",
        json!({
            "source": "default", "schema": "public", "name": "visits",
            "columns": [
                { "name": "id", "type": "bigint", "generated": "identity" },
                { "name": "owner_id", "type": "bigint", "required": true,
                  "references": { "table": "owners", "column": "id", "on_delete": "cascade" } },
                { "name": "day", "type": "date", "required": true }
            ],
            "primary_key": ["id"],
            "unique": [["owner_id", "day"]]
        }),
    ));
    answered(call(
        &s,
        &owner,
        "config_add_index",
        json!({ "source": "default", "table": "visits", "columns": ["day"] }),
    ));
    answered(call(&s, &owner, "config_publish", json!({})));
    let said = apply(&s);
    assert_eq!(release(&s, &owner, 2)["current"], json!(true), "{said}");
    assert_eq!(
        constraints_of(&s, "visits"),
        [
            "visits_day_idx",
            "visits_owner_id_day_key",
            "visits_owner_id_fkey",
            "visits_pkey"
        ]
    );
    assert!(constraints_of(&s, "owners").contains(&"owners_email_key".to_string()));

    let mut db = db(&s);
    db.batch_execute(
        "INSERT INTO public.owners (email) VALUES ('a@example.com');
         INSERT INTO public.visits (owner_id, day) VALUES (1, '2026-12-01');",
    )
    .unwrap();
    let duplicate = db
        .batch_execute("INSERT INTO public.owners (email) VALUES ('a@example.com')")
        .unwrap_err();
    assert_eq!(
        duplicate.code(),
        Some(&postgres::error::SqlState::UNIQUE_VIOLATION)
    );
    db.batch_execute("DELETE FROM public.owners").unwrap();
    let left: i64 = db
        .query_one("SELECT count(*) FROM public.visits", &[])
        .unwrap()
        .get(0);
    assert_eq!(left, 0, "on_delete: cascade");
}

#[test]
fn a_unique_key_over_rows_that_share_a_value_is_refused() {
    let s = deployment("config_schema_unique_refused");
    let owner = person("ann", "owner");
    orders(&s, &owner);
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    db(&s)
        .batch_execute("INSERT INTO public.orders (owner, total) VALUES ('bob', 1), ('bob', 2)")
        .unwrap();
    let file = "databases/default/tables/public_orders.yaml";
    let read = answered(call(
        &s,
        &owner,
        "config_read_document",
        json!({ "path": file }),
    ));
    let content = format!("{}unique:\n- - owner\n", read["content"].as_str().unwrap());
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": file, "content": content }),
    ));
    answered(call(&s, &owner, "config_publish", json!({})));
    apply(&s);
    let refused = release(&s, &owner, 3);
    assert_eq!(refused["state"], json!("refused"), "{refused}");
    assert!(
        refused["outcome"]
            .as_str()
            .unwrap()
            .contains("orders_owner_key"),
        "{refused}"
    );
    assert!(!constraints_of(&s, "orders").contains(&"orders_owner_key".to_string()));
}

fn publish_and_apply(s: &Running, owner: &[(String, String)]) -> Json {
    let queued = answered(call(s, owner, "config_publish", json!({})));
    apply(s);
    release(s, owner, queued["release"].as_i64().unwrap())
}

#[test]
fn checks_renames_and_confirmed_drops_change_a_table_safely() {
    let s = deployment("config_schema_change");
    let owner = person("ann", "owner");
    answered(call(
        &s,
        &owner,
        "config_create_table",
        json!({
            "source": "default", "schema": "public", "name": "items",
            "columns": [
                { "name": "id", "type": "bigint", "generated": "identity" },
                { "name": "code", "type": "text" },
                { "name": "qty", "type": "integer", "check": { "min": 0 } },
                { "name": "note", "type": "text" }
            ],
            "primary_key": ["id"]
        }),
    ));
    assert_eq!(publish_and_apply(&s, &owner)["current"], json!(true));
    let refused = db(&s)
        .batch_execute("INSERT INTO public.items (code, qty) VALUES ('a', -1)")
        .unwrap_err();
    assert_eq!(
        refused.code(),
        Some(&postgres::error::SqlState::CHECK_VIOLATION)
    );
    db(&s)
        .batch_execute(
            "INSERT INTO public.items (code, qty, note) VALUES ('a', 1, 'x'), ('b', 2, 'y'), ('c', 3, NULL)",
        )
        .unwrap();

    // A rename adds the new column and copies the values; the old one stays.
    answered(call(
        &s,
        &owner,
        "config_rename_column",
        json!({ "source": "default", "table": "items", "from": "code", "to": "sku" }),
    ));
    assert_eq!(publish_and_apply(&s, &owner)["current"], json!(true));
    let copied: Vec<(Option<String>, Option<String>)> = db(&s)
        .query("SELECT code, sku FROM public.items ORDER BY id", &[])
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(copied[0], (Some("a".into()), Some("a".into())));

    // A drop with the wrong count is refused with the right one, and then made.
    answered(call(
        &s,
        &owner,
        "config_drop_column",
        json!({ "source": "default", "table": "items", "column": "note", "confirm": 0 }),
    ));
    let refused = publish_and_apply(&s, &owner);
    assert_eq!(refused["state"], json!("refused"), "{refused}");
    let outcome = refused["outcome"].as_str().unwrap();
    assert!(
        outcome.contains("destroys 2 values; to drop it, confirm 2"),
        "{outcome}"
    );
    answered(call(
        &s,
        &owner,
        "config_drop_column",
        json!({ "source": "default", "table": "items", "column": "note", "confirm": 2 }),
    ));
    // The release being served still declares `note`: the release that drops
    // it is applied, and the column goes once that release is served — the
    // applier's next look.
    let applied = publish_and_apply(&s, &owner);
    assert_eq!(applied["current"], json!(true), "{applied}");
    assert!(
        applied["outcome"]
            .as_str()
            .unwrap_or_default()
            .contains("dropped once this release is served"),
        "{applied}"
    );
    assert!(
        columns_of(&s, "items")
            .iter()
            .any(|(name, _, _)| name == "note")
    );
    apply(&s);
    assert!(
        !columns_of(&s, "items")
            .iter()
            .any(|(name, _, _)| name == "note")
    );

    // The old column of the rename is dropped the same way.
    answered(call(
        &s,
        &owner,
        "config_drop_column",
        json!({ "source": "default", "table": "items", "column": "code", "confirm": 3 }),
    ));
    assert_eq!(publish_and_apply(&s, &owner)["current"], json!(true));
    apply(&s);
    assert!(
        !columns_of(&s, "items")
            .iter()
            .any(|(name, _, _)| name == "code")
    );

    // A check over rows that break it is refused, naming the constraint.
    let file = "databases/default/tables/public_items.yaml";
    let read = answered(call(
        &s,
        &owner,
        "config_read_document",
        json!({ "path": file }),
    ));
    let content = read["content"]
        .as_str()
        .unwrap()
        .replace("check:\n    min: 0", "check:\n    min: 2");
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": file, "content": content }),
    ));
    let refused = publish_and_apply(&s, &owner);
    assert_eq!(refused["state"], json!("refused"), "{refused}");
    assert!(
        refused["outcome"]
            .as_str()
            .unwrap()
            .contains("changing a key is not done"),
        "{refused}"
    );
}

fn table_exists(s: &Running, table: &str) -> bool {
    db(s)
        .query_one(
            "SELECT to_regclass($1) IS NOT NULL",
            &[&format!("public.{table}")],
        )
        .unwrap()
        .get(0)
}

#[test]
fn a_table_the_configuration_made_is_dropped_confirmed_and_one_it_did_not_never() {
    let s = deployment("config_schema_drop_table");
    let owner = person("ann", "owner");
    answered(call(
        &s,
        &owner,
        "config_create_table",
        json!({
            "source": "default", "schema": "public", "name": "notes",
            "columns": [
                { "name": "id", "type": "bigint", "generated": "identity" },
                { "name": "body", "type": "text" }
            ],
            "primary_key": ["id"]
        }),
    ));
    assert_eq!(publish_and_apply(&s, &owner)["current"], json!(true));
    db(&s)
        .batch_execute("INSERT INTO public.notes (body) VALUES ('a'), ('b'), ('c')")
        .unwrap();

    // The wrong count: refused with the right one, nothing dropped.
    answered(call(
        &s,
        &owner,
        "config_drop_table",
        json!({ "source": "default", "table": "notes", "confirm": 2 }),
    ));
    let refused = publish_and_apply(&s, &owner);
    assert_eq!(refused["state"], json!("refused"), "{refused}");
    assert!(
        refused["outcome"]
            .as_str()
            .unwrap()
            .contains("destroys 3 rows; to drop it, confirm 3"),
        "{refused}"
    );
    assert!(table_exists(&s, "notes"));

    // Confirmed: the release that drops it is applied; the release being
    // served still names the table, so it goes once that one is not served.
    answered(call(
        &s,
        &owner,
        "config_drop_table",
        json!({ "source": "default", "table": "notes", "confirm": 3 }),
    ));
    let applied = publish_and_apply(&s, &owner);
    assert_eq!(applied["current"], json!(true), "{applied}");
    assert!(
        applied["outcome"]
            .as_str()
            .unwrap_or_default()
            .contains("dropped once this release is served"),
        "{applied}"
    );
    assert!(table_exists(&s, "notes"));
    apply(&s);
    assert!(!table_exists(&s, "notes"));

    // A table the database had before the configuration: tracked, never
    // dropped from here.
    db(&s)
        .batch_execute("CREATE TABLE public.ledger (id integer PRIMARY KEY)")
        .unwrap();
    answered(call(
        &s,
        &owner,
        "config_add_table",
        json!({ "source": "default", "schema": "public", "name": "ledger" }),
    ));
    let result = call(
        &s,
        &owner,
        "config_drop_table",
        json!({ "source": "default", "table": "ledger", "confirm": 0 }),
    );
    assert_eq!(result["isError"], json!(true), "{result}");
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("only tables it made"),
        "{result}"
    );
    // Nor by writing drop_tables by hand: the database's table carries no
    // mark of the configuration.
    let databases = answered(call(
        &s,
        &owner,
        "config_read_document",
        json!({ "path": "databases/databases.yaml" }),
    ));
    let content = databases["content"]
        .as_str()
        .unwrap()
        .replace(
            "  - schema: public\n    name: notes\n    confirm: 3\n",
            "  - schema: public\n    name: notes\n    confirm: 3\n  - schema: public\n    name: ledger\n    confirm: 0\n",
        );
    assert!(content.contains("ledger"), "{content}");
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "databases/databases.yaml", "content": content }),
    ));
    let tables = answered(call(
        &s,
        &owner,
        "config_read_document",
        json!({ "path": "databases/default/tables/tables.yaml" }),
    ));
    let without = tables["content"]
        .as_str()
        .unwrap()
        .lines()
        .filter(|line| !line.contains("ledger"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": "databases/default/tables/tables.yaml", "content": without }),
    ));
    let refused = publish_and_apply(&s, &owner);
    assert_eq!(refused["state"], json!("refused"), "{refused}");
    assert!(
        refused["outcome"]
            .as_str()
            .unwrap()
            .contains("was not made by the configuration"),
        "{refused}"
    );
    assert!(table_exists(&s, "ledger"));
}

#[test]
fn a_type_is_widened_and_a_column_made_required_once_every_row_has_a_value() {
    let s = deployment("config_schema_widen");
    let owner = person("ann", "owner");
    answered(call(
        &s,
        &owner,
        "config_create_table",
        json!({
            "source": "default", "schema": "public", "name": "parcels",
            "columns": [
                { "name": "id", "type": "bigint", "generated": "identity" },
                { "name": "grams", "type": "integer" },
                { "name": "label", "type": "varchar(10)" }
            ],
            "primary_key": ["id"]
        }),
    ));
    assert_eq!(publish_and_apply(&s, &owner)["current"], json!(true));
    db(&s)
        .batch_execute("INSERT INTO public.parcels (grams, label) VALUES (5, 'a'), (7, NULL)")
        .unwrap();

    let file = "databases/default/tables/public_parcels.yaml";
    let read = answered(call(
        &s,
        &owner,
        "config_read_document",
        json!({ "path": file }),
    ));
    let widened = read["content"]
        .as_str()
        .unwrap()
        .replace("type: integer", "type: bigint")
        .replace("type: varchar(10)\n", "type: text\n  required: true\n");
    assert!(widened.contains("required: true"), "{widened}");
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": file, "content": widened }),
    ));
    // A row without a label: refused, saying how many, nothing changed.
    let refused = publish_and_apply(&s, &owner);
    assert_eq!(refused["state"], json!("refused"), "{refused}");
    assert!(
        refused["outcome"]
            .as_str()
            .unwrap()
            .contains("1 rows of parcels have no value in label"),
        "{refused}"
    );
    // The widening is additive and stays; the label is still optional.
    let columns = columns_of(&s, "parcels");
    assert!(
        columns.contains(&("label".into(), "text".into(), "YES".into())),
        "{columns:?}"
    );

    // Given one, the same draft is applied: wider types, a required label.
    db(&s)
        .batch_execute("UPDATE public.parcels SET label = 'b' WHERE label IS NULL")
        .unwrap();
    let applied = publish_and_apply(&s, &owner);
    assert_eq!(applied["current"], json!(true), "{applied}");
    let columns = columns_of(&s, "parcels");
    assert!(
        columns.contains(&("grams".into(), "bigint".into(), "YES".into())),
        "{columns:?}"
    );
    // Required once this release is served — the release before it may
    // still insert a parcel without a label: the applier's next look.
    assert!(
        applied["outcome"]
            .as_str()
            .unwrap_or_default()
            .contains("SET NOT NULL once this release is served"),
        "{applied}"
    );
    assert!(
        columns.contains(&("label".into(), "text".into(), "YES".into())),
        "{columns:?}"
    );
    apply(&s);
    let columns = columns_of(&s, "parcels");
    assert!(
        columns.contains(&("label".into(), "text".into(), "NO".into())),
        "{columns:?}"
    );

    // Narrowing back is refused, saying what to do instead.
    let read = answered(call(
        &s,
        &owner,
        "config_read_document",
        json!({ "path": file }),
    ));
    let narrowed = read["content"].as_str().unwrap().replace(
        "name: grams\n  type: bigint",
        "name: grams\n  type: integer",
    );
    assert!(
        narrowed.contains("name: grams\n  type: integer"),
        "{narrowed}"
    );
    answered(call(
        &s,
        &owner,
        "config_write_document",
        json!({ "path": file, "content": narrowed }),
    ));
    let refused = publish_and_apply(&s, &owner);
    assert_eq!(refused["state"], json!("refused"), "{refused}");
    assert!(
        refused["outcome"]
            .as_str()
            .unwrap()
            .contains("renamed_from"),
        "{refused}"
    );
}
