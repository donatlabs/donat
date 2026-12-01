//! Runtime validation that the REAL server path (`AppState` +
//! `gql::execute_full`) can introspect and serve QUERIES against a MySQL
//! data source — mirroring `sqlite_runtime` but against a live MySQL 8
//! container at `mysql://root:root@127.0.0.1:13306/donat`.
//!
//! This boots an `AppState` from metadata declaring a single `kind: mysql`
//! source pointed at the container, runs `sync_sources()` (boot
//! introspection via `mysql_introspect`), then issues a GraphQL query
//! through `gql::execute_full` and asserts the seeded rows come back.

use std::collections::HashMap;
use std::sync::Arc;

use axum::http::HeaderMap;
use donat_metadata::Metadata;
use donat_schema::Session;
use donat_server::gql;
use donat_server::state::{AppState, Engine, SourceRuntime};
use mysql::prelude::Queryable;
use serde_json::json;

const DEFAULT_MYSQL_URL: &str = "mysql://root:root@127.0.0.1:13306/donat";

fn mysql_url() -> String {
    std::env::var("MYSQL_URL").unwrap_or_else(|_| DEFAULT_MYSQL_URL.to_string())
}

fn external_tests_required() -> bool {
    std::env::var_os("DONAT_EXTERNAL_DB_TESTS").is_some() || std::env::var_os("MYSQL_URL").is_some()
}

/// Open a MySQL connection with a short retry loop (the container may still
/// be starting). Strict compose-backed runs fail when the service is absent;
/// ordinary local unit runs make one quick probe and take the no-service path.
fn connect_with_retry() -> Option<mysql::Conn> {
    let url = mysql_url();
    let attempts = if external_tests_required() { 30 } else { 1 };
    for attempt in 0..attempts {
        match mysql::Conn::new(url.as_str()) {
            Ok(conn) => return Some(conn),
            Err(_) if attempt + 1 < attempts => {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(error) => {
                if external_tests_required() {
                    panic!("MySQL is required at {url}, but connection failed: {error}");
                }
                return None;
            }
        }
    }
    unreachable!("MySQL connection loop always returns")
}

/// Create + seed the `author` table on a clean slate.
fn seed_db(conn: &mut mysql::Conn) {
    // Drop dependents first; a leftover `article` may FK-reference `author`.
    conn.query_drop("DROP TABLE IF EXISTS article")
        .expect("drop article");
    conn.query_drop("DROP TABLE IF EXISTS author")
        .expect("drop author");
    conn.query_drop("CREATE TABLE author (id INT PRIMARY KEY, name VARCHAR(255))")
        .expect("create author");
    conn.query_drop("INSERT INTO author (id, name) VALUES (1, 'Alice'), (2, 'Bob'), (3, 'Carol')")
        .expect("seed author");
}

/// Metadata with one `mysql` source whose `database_url` is the container,
/// tracking `author` (schema = db name `donat`) with a `user` select perm.
fn metadata(db_url: &str) -> Metadata {
    serde_json::from_value(json!({
        "version": 3,
        "sources": [{
            "name": "default",
            "kind": "mysql",
            "configuration": { "connection_info": { "database_url": db_url } },
            "tables": [
                {
                    "table": { "schema": "donat", "name": "author" },
                    "configuration": { "custom_name": "author" },
                    "select_permissions": [
                        { "role": "user", "permission": {
                            "columns": "*", "filter": {}
                        }}
                    ]
                }
            ]
        }]
    }))
    .expect("metadata deserializes")
}

fn session_for(role: &str) -> Session {
    Session {
        role: role.to_string(),
        vars: HashMap::new(),
        backend_request: false,
    }
}

fn app_state(db_url: &str) -> Arc<AppState> {
    Arc::new(AppState {
        rate_limiter: Default::default(),
        call_journal: Default::default(),
        configuration: Default::default(),
        engine: tokio::sync::RwLock::new(Arc::new(Engine::bootstrap(metadata(db_url)))),
        connectors: Arc::new(donat_server::connectors::ConnectorRegistry::empty()),
        default_url: "postgres://unused".to_string(),
        unauthorized_role: None,
        auth: None,
        stringify_numerics: false,
        infer_function_permissions: true,
        jwt: None,
        auth_hook: None,
        http: reqwest::Client::new(),
        allowlist_enabled: false,
        subscription_permits: Arc::new(tokio::sync::Semaphore::new(1_000)),
        subscription_poll_permits: Arc::new(tokio::sync::Semaphore::new(16)),
        storage: Arc::new(donat_storage::StorageRegistry::default()),
        external_base_url: String::new(),
    })
}

#[tokio::test]
async fn mysql_source_served_through_runtime() {
    let url = mysql_url();
    let Some(mut conn) = connect_with_retry() else {
        eprintln!("skipping MySQL runtime test: MySQL is not configured at {url}");
        return;
    };
    seed_db(&mut conn);
    drop(conn);

    let state = app_state(&url);

    // Boot introspection must handle the MySQL source.
    state
        .sync_sources()
        .await
        .expect("sync_sources introspects the mysql source");

    let (status, body) = gql::execute_full(
        &state,
        &session_for("user"),
        &json!({ "query": "{ author { id name } }" }),
        false,
        &HeaderMap::new(),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "body: {body}");

    assert_eq!(
        body,
        json!({ "data": { "author": [
            { "id": 1, "name": "Alice" },
            { "id": 2, "name": "Bob" },
            { "id": 3, "name": "Carol" },
        ]}}),
        "unexpected response body: {body}"
    );

    let pool = match state
        .engine_snapshot()
        .await
        .runtimes
        .get("default")
        .cloned()
    {
        Some(SourceRuntime::Mysql { pool, .. }) => pool,
        _ => panic!("mysql runtime expected"),
    };
    let mut first = pool.get_conn().expect("first pooled checkout");
    let (first_id, sql_mode, group_concat_max_len): (u64, String, u64) = first
        .query_first("SELECT CONNECTION_ID(), @@SESSION.sql_mode, @@SESSION.group_concat_max_len")
        .expect("read initialized session")
        .expect("session row");
    assert!(sql_mode.split(',').any(|mode| mode == "ANSI_QUOTES"));
    assert_eq!(group_concat_max_len, 4_294_967_295);
    drop(first);

    let mut second = pool.get_conn().expect("second pooled checkout");
    let second_id: u64 = second
        .query_first("SELECT CONNECTION_ID()")
        .expect("read connection id")
        .expect("connection id row");
    assert_eq!(
        second_id, first_id,
        "ordinary checkouts should reuse the initialized physical connection"
    );
}
