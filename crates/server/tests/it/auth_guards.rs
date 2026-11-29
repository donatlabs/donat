//! The login's writes that must not outlive a change committed beside them.
//!
//! A key, a rotated key and a connection are each issued for a session that
//! asked for them. The engine checks that session against the person's row
//! before it writes — but the row can change between that read and the write:
//! a password changed, "sign out everywhere", the person blocked, on another
//! replica. The trigger that ends a person's keys and connections ran before
//! the write, so it cannot end what the write adds. These cases call the
//! writes directly with a session the row has already ended, which is what
//! such a race hands them, and expect each to refuse in SQL.

use donat_server::auth::{clients, keys};
use tokio_postgres::NoTls;

use crate::support::TestDatabase;

async fn connect(url: &str) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::connect(url, NoTls)
        .await
        .expect("the test database is available");
    tokio::spawn(connection);
    client
}

/// A person with a role, whose sessions were all ended a moment ago. Answers
/// their id and the first second a session of theirs is honoured from.
async fn person_whose_sessions_ended(client: &tokio_postgres::Client) -> (String, i64) {
    let row = client
        .query_one(
            "insert into donat.auth_user (user_email, user_role, sessions_valid_after) \
             values ('ada@example.test', 'operator', clock_timestamp()) \
             returning user_id, floor(extract(epoch from sessions_valid_after))::bigint + 1",
            &[],
        )
        .await
        .expect("a person");
    (row.get(0), row.get(1))
}

fn seconds(value: i64) -> u64 {
    u64::try_from(value).expect("a time after the epoch")
}

#[tokio::test]
async fn a_key_is_not_issued_or_rotated_for_a_session_its_row_has_ended() {
    let database = TestDatabase::create("auth_guard_keys").await;
    let mut client = connect(&database.url).await;
    let (user_id, valid_from) = person_whose_sessions_ended(&client).await;
    let ended = valid_from - 1;
    let issued_at = seconds(valid_from);
    let expires_at = issued_at + 86_400;

    let refused = keys::issue(
        &client, &user_id, "after", "operator", issued_at, expires_at, ended,
    )
    .await
    .expect("the statement runs");
    assert_eq!(refused, keys::Issue::SessionEnded);

    // The same request from a session the row still honours is issued.
    let created = keys::issue(
        &client, &user_id, "after", "operator", issued_at, expires_at, valid_from,
    )
    .await
    .expect("the statement runs");
    let keys::Issue::Created(created) = created else {
        panic!("a key for a session that stands: {created:?}");
    };
    // Issued for a role the row no longer holds, it is refused as well.
    let refused = keys::issue(
        &client, &user_id, "other", "auditor", issued_at, expires_at, valid_from,
    )
    .await
    .expect("the statement runs");
    assert_eq!(refused, keys::Issue::SessionEnded);

    let refused = keys::rotate(
        &mut client,
        &created.key_id,
        &user_id,
        "operator",
        issued_at,
        0,
        ended,
    )
    .await
    .expect("the statement runs");
    assert_eq!(refused, keys::Rotation::SessionEnded);
    let live: i64 = client
        .query_one(
            "select count(*) from donat.auth_key where revoke_at is null",
            &[],
        )
        .await
        .expect("count")
        .get(0);
    assert_eq!(live, 1, "the key was neither rotated nor replaced");

    database.drop().await;
}

#[tokio::test]
async fn a_connection_is_not_recorded_for_a_session_its_row_has_ended() {
    let database = TestDatabase::create("auth_guard_grants").await;
    let client = connect(&database.url).await;
    let (user_id, valid_from) = person_whose_sessions_ended(&client).await;
    let client_id: String = client
        .query_one(
            "insert into donat.auth_client (client_name, redirect_uris) \
             values ('Conformance Agent', '{http://localhost:33418/callback}') \
             returning client_id::text",
            &[],
        )
        .await
        .expect("a client")
        .get(0);
    let approval = |session_issued_at: i64, user_role: &'static str| clients::Approval {
        client_id: &client_id,
        user_id: &user_id,
        user_role,
        redirect_uri: "http://localhost:33418/callback",
        code_challenge: "",
        session_issued_at,
    };

    let refused = clients::create_grant(&client, &approval(valid_from - 1, "operator"))
        .await
        .expect("the statement runs");
    assert_eq!(refused, None, "approved by a session that has ended");
    let refused = clients::create_grant(&client, &approval(valid_from, "auditor"))
        .await
        .expect("the statement runs");
    assert_eq!(
        refused, None,
        "approved under a role the row no longer holds"
    );
    client
        .execute("update donat.auth_user set blocked = true", &[])
        .await
        .expect("block");
    let refused = clients::create_grant(&client, &approval(valid_from, "operator"))
        .await
        .expect("the statement runs");
    assert_eq!(refused, None, "the person is blocked");
    client
        .execute("update donat.auth_user set blocked = false", &[])
        .await
        .expect("unblock");
    // Unblocking moved nothing; a session from before the block still stands.
    let recorded = clients::create_grant(&client, &approval(valid_from, "operator"))
        .await
        .expect("the statement runs");
    assert!(recorded.is_some(), "approved by a session that stands");

    database.drop().await;
}
