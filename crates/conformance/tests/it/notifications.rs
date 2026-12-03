//! Conformance for notifications (spec 023, ADR api-surfaces/038):
//! `notifications.yaml`, the engine's notification tables, the binding of a
//! chat through `/start <code>` on a Telegram channel's webhook route, the
//! delivery rows four engine events write, and the loop that sends them —
//! against a stub Bot API the instance is pointed at with
//! `config.settings.bot_api_origin`.
//!
//! These are Donat-owned cases. What a row holds is read from the table; what
//! a message said is read from what the stub was sent. Every wait is on a row
//! reaching a state, bounded by a deadline that only an event that never
//! comes reaches.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use donat_conformance::provider_stub::{self, ProviderStub, ScriptedResponse};
use donat_conformance::{
    FixtureColumn, FixtureColumnType, Running, Suite, TableFixture, VALIDATE_SESSION_ENV,
    engine_binary, pg_admin_url,
};
use donat_metadata::McpMetadata;
use serde_json::{Value as Json, json};

const TOKEN: &str = "123456ABC";
const SECRET: &str = "conformance-telegram-secret";
const SEND: &str = "/bot123456ABC/sendMessage";
const WEBHOOK: &str = "/v1/connectors/workspace_bot/webhooks";
const PANEL: &str = "https://panel.example.com";

/// The sender's timings in these suites, in milliseconds.
const POLL_MS: u64 = 50;
const RETRY_MS: u64 = 100;
/// Long enough that `queued` below is checked, and moved out of the way,
/// well before the held send times out and the sender would claim it.
const SEND_TIMEOUT_MS: u64 = 3_000;
/// The engine's ceiling on attempts of one delivery.
const MAX_ATTEMPTS: u64 = 5;

/// The longest one owed delivery can take to leave `pending` or in flight:
/// five attempts, each at most a send timeout and a poll, and the backoff
/// before each next one — 100, 200, 400, 800 ms — so 5 × (3000 + 50) + 1500
/// = 16750 ms. The sender works one delivery at a time, so `n` outstanding take
/// at most n times that; 10 s more is the allowance for a loaded runner's
/// scheduling and connections.
fn settle_bound(outstanding: u64) -> Duration {
    let backoff: u64 = (0..MAX_ATTEMPTS - 1).map(|n| RETRY_MS << n).sum();
    let one = MAX_ATTEMPTS * (SEND_TIMEOUT_MS + POLL_MS) + backoff;
    Duration::from_millis(10_000 + outstanding.max(1) * one)
}

const ITEM: &[FixtureColumn] = &[
    FixtureColumn {
        name: "id",
        ty: FixtureColumnType::BigInt,
        nullable: false,
        primary_key: true,
    },
    FixtureColumn {
        name: "name",
        ty: FixtureColumnType::Text,
        nullable: false,
        primary_key: false,
    },
];

fn sent_ok() -> ScriptedResponse {
    ScriptedResponse::ok(json!({
        "ok": true,
        "result": { "message_id": 1, "date": 1, "chat": { "id": "$request:/chat_id" } }
    }))
}

/// `staff` asks, `manager` decides and reads, `operator` is told of failed
/// processes. A supervised insert, the unanswered-question block, and a
/// process that fails as it starts.
fn deployment(name: &str, stub: &ProviderStub) -> Running {
    let s = Suite::new(name)
        .with_migrations()
        .env("DONAT_NOTIFICATION_POLL_MILLISECONDS", &POLL_MS.to_string())
        .env(
            "DONAT_NOTIFICATION_RETRY_MILLISECONDS",
            &RETRY_MS.to_string(),
        )
        .env(
            "DONAT_NOTIFICATION_SEND_TIMEOUT_MILLISECONDS",
            &SEND_TIMEOUT_MS.to_string(),
        )
        .env("DONAT_PROCESS_POLL_MILLISECONDS", "50")
        .env("CONFORMANCE_TELEGRAM_TOKEN", TOKEN)
        .env("CONFORMANCE_TELEGRAM_SECRET", SECRET)
        .start();
    s.install_table(&TableFixture {
        name: "item",
        columns: ITEM,
        rows: vec![],
        role: "staff",
        allow_aggregations: false,
        mutations: true,
    });
    for role in ["manager", "operator"] {
        s.add_select_permission("item", role, json!("*"), json!({}), false);
    }
    // An approver may make the call it decides.
    s.add_insert_permission_document("item", "manager", json!({ "columns": "*", "check": {} }));
    s.set_mcp_metadata(
        serde_yaml::from_str::<McpMetadata>(&format!(
            "\
table_tools:
  - table: {{ schema: {schema}, name: item }}
    operations:
      - {{ operation: insert, name: add_item, description: Add an item., permissions: [staff], approval: {{ by: [manager] }} }}
context:
  permissions: [staff, manager, operator]
  unanswered:
    roles: [staff]
    readers: [manager]
",
            schema = s.schema
        ))
        .expect("mcp.yaml parses"),
    );
    let base = stub.base_url().trim_end_matches('/').to_string();
    s.edit_metadata(|metadata| {
        metadata.connectors = serde_json::from_value(json!([{
            "name": "workspace_bot",
            "module": "telegram",
            "config": {
                "endpoint_identity": "workspace_bot",
                "credential_identity": "workspace_bot_credential",
                "secret_key": { "value_from_env": "CONFORMANCE_TELEGRAM_TOKEN" },
                "webhook_secret": { "value_from_env": "CONFORMANCE_TELEGRAM_SECRET" },
                "settings": { "bot_api_origin": base }
            },
            "operations": [{
                "name": "message.send",
                "capacity": { "max_in_flight": 4, "rate_limit": { "permits": 50, "per": "1s", "burst": 10 } }
            }]
        }]))
        .expect("connectors parse");
        metadata.processes = serde_yaml::from_str(
            "\
- name: refund_order
  kind: process
  version: 1
  source: default
  permissions: [{ role: staff }]
  input: [{ name: request_id, type: uuid! }]
  output: [{ name: status, type: string! }]
  idempotency: { key: { input: request_id } }
  start_at: boom
  states:
    - id: boom
      fail: { code: refused, message: the refund was refused }
",
        )
        .expect("flows parse");
        metadata.commands = serde_yaml::from_str(
            "\
- name: start_refund
  source: default
  permissions: [{ role: staff }]
  arguments: [{ name: request_id, type: uuid! }]
  steps: []
  result: { request_id: { arg: request_id } }
  idempotency: { key: { argument: request_id }, scope: command, retention: 1d }
  effects:
    - start_process:
        process: refund_order
        input: { request_id: { arg: request_id } }
        idempotency_key: { argument: request_id }
",
        )
        .expect("commands parse");
    });
    s.set_notifications(json!({
        "channels": [{ "name": "telegram", "connector": "workspace_bot", "bot_username": "donat_test_bot" }],
        "notify": [
            { "on": "approval.requested", "to": "deciders", "via": ["telegram"] },
            { "on": "approval.requested", "to": { "roles": ["staff"] }, "via": ["telegram"] },
            { "on": "approval.decided", "to": "requester", "via": ["telegram"] },
            { "on": "question.unanswered", "to": "readers", "via": ["telegram"] },
            { "on": "process.failed", "process": "refund_order", "to": { "roles": ["operator"] }, "via": ["telegram"] }
        ],
        "link_base": PANEL,
        "readers": ["manager"]
    }));
    s
}

fn database(s: &Running) -> postgres::Client {
    postgres::Client::connect(s.db_url(), postgres::NoTls).expect("connect to the suite database")
}

fn person(role: &str, subject: &str) -> Vec<(String, String)> {
    vec![
        ("X-Donat-Role".to_string(), role.to_string()),
        ("X-Donat-User-Id".to_string(), subject.to_string()),
    ]
}

#[track_caller]
fn call_tool(s: &Running, headers: &[(String, String)], name: &str, arguments: Json) -> Json {
    let (status, response) = s.post(
        "/mcp",
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
        headers,
    );
    assert_eq!(status, 200, "{response}");
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

#[track_caller]
fn answered(result: &Json) -> Json {
    assert_eq!(result["isError"], json!(false), "{result}");
    result["structuredContent"].clone()
}

#[track_caller]
fn listed_tools(s: &Running, headers: &[(String, String)]) -> Vec<String> {
    let (status, response) = s.post(
        "/mcp",
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        headers,
    );
    assert_eq!(status, 200, "{response}");
    response["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("tools/list answers a list: {response}"))
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect()
}

/// A Telegram update the bot receives: `text` in chat `chat`.
fn update(chat: i64, text: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "update_id": 10_000 + chat,
        "message": { "message_id": 1, "date": 1, "chat": { "id": chat }, "from": { "id": chat }, "text": text }
    }))
    .unwrap()
}

fn deliver(s: &Running, body: &[u8], secret: &str) -> u16 {
    s.post_bytes(
        WEBHOOK,
        body,
        &[
            (
                "X-Telegram-Bot-Api-Secret-Token".to_string(),
                secret.to_string(),
            ),
            ("Content-Type".to_string(), "application/json".to_string()),
        ],
    )
    .0
}

/// Connect `role`/`subject` to chat `chat`: ask for a code, send it back.
#[track_caller]
fn bind(s: &Running, role: &str, subject: &str, chat: i64) -> String {
    let connected = answered(&call_tool(
        s,
        &person(role, subject),
        "connect_notification_channel",
        json!({ "channel": "telegram" }),
    ));
    let code = connected["code"].as_str().expect("a code").to_string();
    assert_eq!(
        connected["link"],
        json!(format!("https://t.me/donat_test_bot?start={code}"))
    );
    assert_eq!(
        deliver(s, &update(chat, &format!("/start {code}")), SECRET),
        200
    );
    code
}

/// `(role, subject, address)` of every binding.
fn bindings(s: &Running) -> Vec<(String, String, String)> {
    database(s)
        .query(
            "SELECT role, subject, address FROM donat.notification_binding ORDER BY role, subject",
            &[],
        )
        .expect("read the bindings")
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect()
}

/// Wait until no delivery is pending or being sent, and return `(event,
/// address, status)` of every delivery but the connection confirmations.
fn settled(s: &Running) -> Vec<(String, String, String)> {
    settled_except(s, &[])
}

/// [`settled`], where the deliveries of `unknown` items may stay unknown.
fn settled_except(s: &Running, unknown: &[&str]) -> Vec<(String, String, String)> {
    let mut deadline = None;
    let unknown = unknown
        .iter()
        .map(|item| item.to_string())
        .collect::<Vec<_>>();
    loop {
        let mut db = database(s);
        // A claimed delivery is `unknown` until what came of it is recorded.
        let pending: i64 = db
            .query_one(
                "SELECT count(*) FROM donat.notification_delivery
                  WHERE status = 'pending' OR (status = 'unknown' AND NOT item = ANY($1))",
                &[&unknown],
            )
            .unwrap()
            .get(0);
        // Bounded by what was outstanding when the wait began.
        let deadline = *deadline.get_or_insert_with(|| {
            Instant::now() + settle_bound(u64::try_from(pending).unwrap_or(0))
        });
        if pending == 0 {
            return db
                .query(
                    "SELECT d.event, b.address, d.status FROM donat.notification_delivery d
                       JOIN donat.notification_binding b ON b.id = d.binding_id
                      WHERE d.event <> 'channel.connected'
                      ORDER BY d.event, b.address",
                    &[],
                )
                .unwrap()
                .iter()
                .map(|row| (row.get(0), row.get(1), row.get(2)))
                .collect();
        }
        assert!(Instant::now() < deadline, "deliveries never settled");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// What the stub was sent to `chat`, not counting the confirmations.
fn messages_to(stub: &ProviderStub, chat: i64) -> Vec<Json> {
    stub.calls_for(SEND)
        .into_iter()
        .map(|call| call.body)
        .filter(|body| body["chat_id"] == json!(chat))
        .filter(|body| {
            !body["text"]
                .as_str()
                .unwrap_or_default()
                .starts_with("Connected")
        })
        .collect()
}

fn row(event: &str, address: &str, status: &str) -> (String, String, String) {
    (event.to_string(), address.to_string(), status.to_string())
}

#[test]
fn a_waiting_call_tells_its_deciders_and_its_decision_tells_the_one_who_asked() {
    let stub = provider_stub::spawn();
    stub.set_default(SEND, sent_ok());
    let s = deployment("notifications_events", &stub);

    // The binding tools go to every role a rule could reach; the log to its
    // readers only.
    let staff = listed_tools(&s, &person("staff", "s1"));
    assert!(
        staff.contains(&"connect_notification_channel".to_string()),
        "{staff:?}"
    );
    assert!(
        !staff.contains(&"list_notification_deliveries".to_string()),
        "{staff:?}"
    );
    let manager = listed_tools(&s, &person("manager", "m1"));
    assert!(
        manager.contains(&"list_notification_deliveries".to_string()),
        "{manager:?}"
    );

    // A code binds once, and only through a verified delivery.
    let code = bind(&s, "manager", "m1", 1001);
    assert_eq!(
        deliver(&s, &update(9999, &format!("/start {code}")), SECRET),
        200
    );
    assert_eq!(
        deliver(
            &s,
            &update(8888, &format!("/start {code}")),
            "not-the-secret"
        ),
        400
    );
    assert_eq!(
        bindings(&s),
        vec![("manager".into(), "m1".into(), "1001".into())],
        "a reused code bound nothing"
    );
    // Every /start is acknowledged, a bare one and one addressed to the bot
    // too, and binds nothing without a code.
    assert_eq!(deliver(&s, &update(7777, "/start"), SECRET), 200);
    assert_eq!(
        deliver(&s, &update(7777, "/start@donat_test_bot"), SECRET),
        200
    );
    assert_eq!(deliver(&s, &update(7777, "/start not a code"), SECRET), 200);
    assert_eq!(bindings(&s).len(), 1);
    // Another delivery to the bot keeps today's answer.
    assert_eq!(deliver(&s, &update(1001, "hello"), SECRET), 503);
    bind(&s, "staff", "s1", 2001);
    // The person who asks, at a role that decides: never told of their own call.
    bind(&s, "manager", "s1", 3001);
    bind(&s, "operator", "o1", 4001);
    // A decider of another tenant.
    database(&s)
        .execute(
            "INSERT INTO donat.notification_binding (channel, subject, role, tenant, address)
             VALUES ('telegram', 'm9', 'manager', 'other', '9001')",
            &[],
        )
        .unwrap();
    let channels = answered(&call_tool(
        &s,
        &person("manager", "m1"),
        "notification_channels",
        json!({}),
    ));
    assert_eq!(
        channels["channels"][0]["connected"],
        json!(true),
        "{channels}"
    );
    assert_eq!(
        channels["channels"][0]["kind"],
        json!("telegram"),
        "{channels}"
    );

    // The call waits, and its decider is told once.
    let waiting = answered(&call_tool(
        &s,
        &person("staff", "s1"),
        "add_item",
        json!({ "objects": [{ "id": 1, "name": "secret-lamp" }] }),
    ));
    let id = waiting["approval"]["id"]
        .as_str()
        .expect("it waits")
        .to_string();
    assert_eq!(settled(&s), vec![row("approval.requested", "1001", "sent")]);
    let told = messages_to(&stub, 1001);
    assert_eq!(told.len(), 1, "{told:?}");
    let link = format!("{PANEL}/approvals?request={id}");
    assert_eq!(
        told[0]["text"],
        json!(format!("s1 asks to run add_item. Decide: {link}"))
    );
    assert_eq!(
        told[0]["reply_markup"],
        json!({ "inline_keyboard": [[{ "text": "Open", "url": link }]] })
    );
    assert!(!told[0].to_string().contains("secret-lamp"), "{told:?}");
    assert!(messages_to(&stub, 3001).is_empty());
    assert!(messages_to(&stub, 9001).is_empty());

    // Approving it tells the person who asked.
    answered(&call_tool(
        &s,
        &person("manager", "m1"),
        "approve_call",
        json!({ "id": id }),
    ));
    assert_eq!(
        settled(&s),
        vec![
            row("approval.decided", "2001", "sent"),
            row("approval.requested", "1001", "sent")
        ]
    );
    assert_eq!(
        messages_to(&stub, 2001)[0]["text"],
        json!(format!("Your request to run add_item was approved. {link}"))
    );

    // A question an agent could not answer tells its readers, never its text.
    answered(&call_tool(
        &s,
        &person("staff", "s1"),
        "report_unanswered",
        json!({ "question": "what is the secret margin?", "reason": "no_data" }),
    ));
    let rows = settled(&s);
    assert!(
        rows.contains(&row("question.unanswered", "1001", "sent")),
        "{rows:?}"
    );
    // s1 reported it: never told of their own question, at any role.
    assert!(
        !rows
            .iter()
            .any(|(event, address, _)| event == "question.unanswered" && address == "3001"),
        "{rows:?}"
    );
    let question = messages_to(&stub, 1001).pop().unwrap();
    assert!(
        question["text"].as_str().unwrap().starts_with(
            "A question went unanswered (no_data). https://panel.example.com/questions/"
        ),
        "{question}"
    );
    assert!(!question.to_string().contains("secret margin"));

    // A process that fails tells the role its rule names.
    let request_id = "1b0e4a8c-58f6-4f43-9c1e-3a3b5c0d9e11";
    let (status, body) = s.post(
        "/v1/graphql",
        &json!({ "query": format!("mutation {{ start_refund(request_id: \"{request_id}\") {{ request_id }} }}") }),
        &person("staff", "s1"),
    );
    assert_eq!(status, 200, "{body}");
    assert!(body.get("errors").is_none(), "{body}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while messages_to(&stub, 4001).is_empty() {
        assert!(Instant::now() < deadline, "the failed process told nobody");
        std::thread::sleep(Duration::from_millis(50));
    }
    let failed = &messages_to(&stub, 4001)[0];
    let text = failed["text"].as_str().unwrap();
    assert!(
        text.starts_with("refund_order ")
            && text.contains(" failed in boom. https://panel.example.com/processes/"),
        "{text}"
    );

    // The log: who was told what, how it went, never an address.
    let log = answered(&call_tool(
        &s,
        &person("manager", "m1"),
        "list_notification_deliveries",
        json!({ "event": "approval.requested" }),
    ));
    let deliveries = log["deliveries"].as_array().unwrap();
    assert_eq!(deliveries.len(), 1, "{log}");
    assert_eq!(deliveries[0]["recipient_subject"], json!("m1"));
    assert_eq!(deliveries[0]["status"], json!("sent"));
    assert!(!log.to_string().contains("1001"), "{log}");
    let confirmations = answered(&call_tool(
        &s,
        &person("manager", "m1"),
        "list_notification_deliveries",
        json!({ "event": "channel.connected" }),
    ));
    assert_eq!(
        confirmations["deliveries"].as_array().map(Vec::len),
        Some(4),
        "{confirmations}"
    );
    // Not a reader: the tool does not exist for them.
    let refused = call_tool(
        &s,
        &person("staff", "s1"),
        "list_notification_deliveries",
        json!({}),
    );
    assert_eq!(refused["isError"], json!(true), "{refused}");

    // Disconnecting removes the binding.
    let gone = answered(&call_tool(
        &s,
        &person("staff", "s1"),
        "disconnect_notification_channel",
        json!({ "channel": "telegram" }),
    ));
    assert_eq!(gone["disconnected"], json!(true));
    assert!(
        !bindings(&s)
            .iter()
            .any(|(role, subject, _)| role == "staff" && subject == "s1")
    );
}

#[test]
fn a_refused_send_is_tried_again_and_one_without_an_answer_is_never_repeated() {
    let stub = provider_stub::spawn();
    stub.set_default(SEND, sent_ok());
    let s = deployment("notifications_sending", &stub);
    bind(&s, "manager", "m1", 1001);
    settled(&s);
    let owed = |s: &Running, item: &str| {
        database(s)
            .execute(
                "INSERT INTO donat.notification_delivery
                    (event, item, channel, binding_id, recipient_subject, recipient_role, tenant, body, link)
                 SELECT 'approval.requested', $1, 'telegram', id, subject, role, tenant, 'notice', '/approvals'
                   FROM donat.notification_binding WHERE subject = 'm1'",
                &[&item],
            )
            .unwrap();
    };
    let set_due = |s: &Running, item: &str, when: &str| {
        database(s)
            .execute(
                &format!(
                    "UPDATE donat.notification_delivery SET next_attempt_at = {when} WHERE item = $1"
                ),
                &[&item],
            )
            .unwrap();
    };
    let state = |s: &Running, item: &str| -> (String, i32, Option<i32>) {
        let row = database(s)
            .query_one(
                "SELECT status, attempts, provider_status FROM donat.notification_delivery WHERE item = $1",
                &[&item],
            )
            .unwrap();
        (row.get(0), row.get(1), row.get(2))
    };

    // A 502 is a refusal for now: tried again, then sent.
    stub.script(SEND, vec![ScriptedResponse::status(502)]);
    owed(&s, "retried");
    settled(&s);
    assert_eq!(state(&s, "retried"), ("sent".to_string(), 2, None));

    // A 403 is a refusal for good: failed, with the status and nothing else.
    stub.script(SEND, vec![ScriptedResponse::status(403)]);
    owed(&s, "refused");
    settled(&s);
    assert_eq!(state(&s, "refused"), ("failed".to_string(), 1, Some(403)));

    // No answer within the deadline: unknown, and never sent again.
    let before = stub.count_for(SEND);
    stub.hold(SEND);
    owed(&s, "ambiguous");
    assert!(stub.await_held(SEND, 1, Duration::from_secs(10)));
    // Only the row being sent is claimed: what waits behind it stays pending,
    // so a sender stopped now loses nothing it never tried.
    owed(&s, "queued");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(state(&s, "queued").0, "pending");
    // Then out of the way: the stub holds every send while it holds this
    // one, so `queued`, claimed once the first send times out, would itself
    // be held past its timeout on a slow runner and end `unknown` too.
    set_due(&s, "queued", "now() + interval '1 hour'");
    let deadline = Instant::now() + Duration::from_secs(10);
    while state(&s, "ambiguous").0 != "unknown" {
        assert!(Instant::now() < deadline, "the send never became unknown");
        std::thread::sleep(Duration::from_millis(50));
    }
    // Past the send's deadline, while the provider still holds it: the
    // engine gave up waiting, and does not send it again.
    std::thread::sleep(Duration::from_millis(SEND_TIMEOUT_MS + 1_000));
    assert_eq!(state(&s, "ambiguous"), ("unknown".to_string(), 1, None));
    stub.release(SEND);
    set_due(&s, "queued", "now()");
    owed(&s, "after");
    settled_except(&s, &["ambiguous"]);
    assert_eq!(state(&s, "after").0, "sent");
    // The held send is counted once it is answered; the next one after it.
    let deadline = Instant::now() + Duration::from_secs(10);
    while stub.count_for(SEND) < before + 3 {
        assert!(
            Instant::now() < deadline,
            "the stub never counted both sends"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        stub.count_for(SEND),
        before + 3,
        "the ambiguous send was repeated"
    );
    assert_eq!(state(&s, "ambiguous"), ("unknown".to_string(), 1, None));
}

#[test]
fn an_event_that_rolls_back_tells_nobody() {
    let stub = provider_stub::spawn();
    stub.set_default(SEND, sent_ok());
    let s = deployment("notifications_rollback", &stub);
    bind(&s, "manager", "m1", 1001);
    settled(&s);
    // The delivery cannot be written: the question it belongs to is not kept
    // either, because both are one transaction.
    database(&s)
        .batch_execute(
            "ALTER TABLE donat.notification_delivery
               ADD CONSTRAINT conformance_refuses CHECK (event <> 'question.unanswered')",
        )
        .unwrap();
    let refused = call_tool(
        &s,
        &person("staff", "s1"),
        "report_unanswered",
        json!({ "question": "anything?", "reason": "no_data" }),
    );
    assert_eq!(refused["isError"], json!(true), "{refused}");
    let kept: i64 = database(&s)
        .query_one("SELECT count(*) FROM donat.unanswered_question", &[])
        .unwrap()
        .get(0);
    assert_eq!(kept, 0);
    assert_eq!(settled(&s), vec![]);

    // A failed process is the exception: its failure is recorded even when
    // the notice about it cannot be written.
    bind(&s, "operator", "o1", 4001);
    database(&s)
        .batch_execute(
            "ALTER TABLE donat.notification_delivery
               ADD CONSTRAINT conformance_refuses_failures CHECK (event <> 'process.failed')",
        )
        .unwrap();
    let (status, body) = s.post(
        "/v1/graphql",
        &json!({ "query": "mutation { start_refund(request_id: \"5d2c1f0e-3a1b-4c7d-8e9f-0a1b2c3d4e5f\") { request_id } }" }),
        &person("staff", "s1"),
    );
    assert_eq!(status, 200, "{body}");
    assert!(body.get("errors").is_none(), "{body}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let failed: i64 = database(&s)
            .query_one(
                "SELECT count(*) FROM donat.process_instances
                  WHERE process_name = 'refund_order' AND status = 'failed'",
                &[],
            )
            .unwrap()
            .get(0);
        if failed == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "the failure was never recorded");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(settled(&s), vec![]);
}

#[test]
fn forgetting_a_person_removes_their_bindings() {
    let stub = provider_stub::spawn();
    stub.set_default(SEND, sent_ok());
    let s = deployment("notifications_forget", &stub);
    bind(&s, "manager", "m1", 1001);
    bind(&s, "staff", "s1", 2001);
    settled(&s);
    let forget = |confirm: &str| {
        Command::new(engine_binary())
            .args([
                "notifications",
                "forget",
                "--source",
                "default",
                "--subject",
                "m1",
                "--confirm",
            ])
            .arg(confirm)
            .arg("--metadata-dir")
            .arg(s.metadata_dir())
            .env("DONAT_DATABASE_URL", s.db_url())
            .output()
            .expect("run donat notifications forget")
    };
    let pasted = forget("someone-else");
    assert!(!pasted.status.success());
    let output = forget("m1");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        bindings(&s),
        vec![("staff".into(), "s1".into(), "2001".into())]
    );
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn with_db(admin_url: &str, db: &str) -> String {
    let (prefix, _) = admin_url.rsplit_once('/').expect("PG_URL has a db path");
    format!("{prefix}/{db}")
}

fn fresh_db(name: &str) -> String {
    let admin = pg_admin_url();
    let mut client = postgres::Client::connect(&admin, postgres::NoTls).expect("connect to PG_URL");
    client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
        .unwrap();
    client
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .unwrap();
    let url = with_db(&admin, name);
    postgres::Client::connect(&url, postgres::NoTls)
        .unwrap()
        .batch_execute("CREATE TABLE item (id INT PRIMARY KEY)")
        .unwrap();
    let migrations = donat_conformance::fixture_root().join("../../../migrations");
    let output = Command::new(engine_binary())
        .args(["migrate", "--migrations-dir"])
        .arg(&migrations)
        .env("DONAT_DATABASE_URL", &url)
        .output()
        .expect("run donat migrate");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    url
}

fn drop_db(name: &str) {
    let mut client =
        postgres::Client::connect(&pg_admin_url(), postgres::NoTls).expect("connect to PG_URL");
    let _ = client.batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"));
}

/// A metadata directory over `item`, with `notifications` as the file.
fn metadata_dir(notifications: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "donat_conf_notifications_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    for (file, text) in [
        ("version.yaml", "version: 3\n"),
        (
            "databases/databases.yaml",
            "- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url: { from_env: DONAT_DATABASE_URL }
  tables:
    - table: { schema: public, name: item }
      select_permissions:
        - role: staff
          permission: { columns: '*', filter: {} }
        - role: manager
          permission: { columns: '*', filter: {} }
      insert_permissions:
        - role: staff
          permission: { columns: '*', check: {} }
        - role: manager
          permission: { columns: '*', check: {} }
",
        ),
        (
            "connectors.yaml",
            "- name: workspace_bot
  module: telegram
  config:
    endpoint_identity: workspace_bot
    credential_identity: workspace_bot_credential
    secret_key: { value_from_env: CONFORMANCE_TELEGRAM_TOKEN }
    webhook_secret: { value_from_env: CONFORMANCE_TELEGRAM_SECRET }
  operations:
    - name: message.send
      capacity: { max_in_flight: 4, rate_limit: { permits: 50, per: 1s, burst: 10 } }
",
        ),
        (
            "mcp.yaml",
            "table_tools:
  - table: { schema: public, name: item }
    operations:
      - { operation: insert, name: add_item, description: Add an item., permissions: [staff], approval: { by: [manager] } }
",
        ),
        ("notifications.yaml", notifications),
    ] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

fn validate(dir: &Path, db: &str) -> (bool, String) {
    let output = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(dir)
        .env("DONAT_DATABASE_URL", db)
        .env("CONFORMANCE_TELEGRAM_TOKEN", TOKEN)
        .env("CONFORMANCE_TELEGRAM_SECRET", SECRET)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .output()
        .expect("run donat validate");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

const CHANNEL: &str = "channels:
  - { name: telegram, connector: workspace_bot, bot_username: donat_test_bot }
";

#[test]
fn validate_accepts_a_declaration_and_refuses_each_mistake_by_name() {
    let db = fresh_db("conf_notifications_validate");
    let good = format!(
        "{CHANNEL}notify:\n  - {{ on: approval.requested, to: deciders, via: [telegram] }}\nlink_base: {PANEL}\n"
    );
    let (ok, output) = validate(&metadata_dir(&good), &db);
    assert!(ok, "{output}");

    for (notifications, refusal) in [
        (
            format!("{CHANNEL}notify:\n  - {{ on: row.inserted, to: deciders, via: [telegram] }}\nlink_base: {PANEL}\n"),
            "notify[0]: `row.inserted` is not an event a notification is sent on",
        ),
        (
            format!("{CHANNEL}notify:\n  - {{ on: approval.decided, to: deciders, via: [telegram] }}\nlink_base: {PANEL}\n"),
            "notify[0] (approval.decided): to: deciders is only for `approval.requested`",
        ),
        (
            format!("{CHANNEL}notify:\n  - {{ on: approval.requested, to: {{ roles: [ghost] }}, via: [telegram] }}\nlink_base: {PANEL}\n"),
            "notify[0] (approval.requested): role `ghost` holds no permission anywhere in this deployment",
        ),
        (
            format!("{CHANNEL}notify:\n  - {{ on: approval.requested, to: deciders, via: [mail] }}\nlink_base: {PANEL}\n"),
            "notify[0] (approval.requested): channel `mail` is not declared in notifications.channels",
        ),
        (
            "channels:\n  - { name: telegram, connector: missing_bot, bot_username: donat_test_bot }\n".to_string(),
            "channel `telegram` names connector `missing_bot`, which connectors.yaml does not declare",
        ),
        (
            format!("{CHANNEL}notify:\n  - {{ on: process.failed, process: refund_order, to: {{ roles: [staff] }}, via: [telegram] }}\nlink_base: {PANEL}\n"),
            "notify[0] (process.failed): process `refund_order` is not declared in flows.yaml",
        ),
        (
            format!("{CHANNEL}notify:\n  - {{ on: question.unanswered, to: readers, via: [telegram] }}\nlink_base: {PANEL}\n"),
            "notify[0] (question.unanswered): to: readers needs context.unanswered in mcp.yaml",
        ),
        (
            format!("{CHANNEL}notify:\n  - {{ on: approval.requested, to: deciders, via: [telegram] }}\n"),
            "notifications.yaml declares rules and no link_base, and the engine's own login is off",
        ),
    ] {
        let (ok, output) = validate(&metadata_dir(&notifications), &db);
        assert!(!ok, "{notifications}\n{output}");
        assert!(output.contains(refusal), "expected: {refusal}\nsaid: {output}");
    }
    drop_db("conf_notifications_validate");
}
