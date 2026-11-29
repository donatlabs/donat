//! Reading `donat.auth_event`, the sign-in journal, the way the login suites
//! need to.
//!
//! The engine writes a row off the request's path, so a case that has just
//! seen an answer waits for the row — on the row appearing, never on a clock.

use std::time::{Duration, Instant};

use serde_json::Value as Json;

/// Every row of the journal, oldest first, as JSON (`row_to_json`).
pub fn journal(db_url: &str) -> Vec<Json> {
    let mut client =
        postgres::Client::connect(db_url, postgres::NoTls).expect("connect to suite db");
    client
        .query(
            "select row_to_json(e)::text from donat.auth_event e order by event_id",
            &[],
        )
        .expect("read the journal")
        .iter()
        .map(|row| serde_json::from_str(row.get::<_, &str>(0)).expect("a journal row"))
        .collect()
}

/// The rows of `kind`, oldest first, once there are at least `count` of them.
/// Panics after fifteen seconds without them.
pub fn journaled(db_url: &str, kind: &str, count: usize) -> Vec<Json> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let rows: Vec<Json> = journal(db_url)
            .into_iter()
            .filter(|row| row["kind"] == kind)
            .collect();
        if rows.len() >= count {
            return rows;
        }
        assert!(
            Instant::now() < deadline,
            "waiting for {count} `{kind}` events; the journal holds {:?}",
            journal(db_url)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
