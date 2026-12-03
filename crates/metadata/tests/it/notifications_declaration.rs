//! `notifications.yaml` (spec 023): which engine event tells whom, through
//! which connector — refused by name at load when a rule does not fit its
//! event, names something the deployment does not declare, or sends through a
//! connector that cannot notify.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use donat_metadata::notifications::{NotificationRecipients, RecipientSet, RoleRecipients};
use donat_metadata::{LoadError, load_metadata_dir};

static COUNTER: AtomicU32 = AtomicU32::new(0);

const DATABASES: &str = "- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url: postgres://unused
  tables:
    - table: { schema: public, name: item }
      select_permissions:
        - role: staff
          permission: { columns: '*', filter: {} }
        - role: manager
          permission: { columns: '*', filter: {} }
        - role: operator
          permission: { columns: '*', filter: {} }
      insert_permissions:
        - role: staff
          permission: { columns: '*', check: {} }
";

const CONNECTORS: &str = "- name: workspace_bot
  module: telegram
  config:
    endpoint_identity: bot
    credential_identity: bot_credential
    secret_key: { value_from_env: BOT_TOKEN }
    webhook_secret: { value_from_env: BOT_SECRET }
  operations:
    - name: message.send
- name: quiet_bot
  module: telegram
  config:
    endpoint_identity: quiet
    credential_identity: quiet_credential
    secret_key: { value_from_env: BOT_TOKEN }
    webhook_secret: { value_from_env: BOT_SECRET }
  operations:
    - name: chat.get
- name: crm
  module: http
  config:
    endpoint_identity: crm
    credential_identity: crm_credential
";

/// A supervised insert and the unanswered-question block, unless `mcp` says
/// otherwise.
const MCP: &str = "table_tools:
  - table: { schema: public, name: item }
    operations:
      - { operation: insert, name: add_item, description: Add an item., permissions: [staff], approval: { by: [manager] } }
context:
  permissions: [staff, manager]
  unanswered:
    roles: [staff]
    readers: [manager]
";

const GOOD: &str = "channels:
  - name: telegram
    connector: workspace_bot
    bot_username: workspace_bot
notify:
  - on: approval.requested
    to: deciders
    via: [telegram]
  - on: approval.decided
    to: requester
    via: [telegram]
  - on: question.unanswered
    to: readers
    via: [telegram]
  - on: approval.decided
    to: { roles: [operator] }
    via: [telegram]
link_base: https://workspace.example.com
readers: [manager]
";

fn deployment(mcp: &str, notifications: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "donat_metadata_notifications_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(dir.join("databases/databases.yaml"), DATABASES).unwrap();
    std::fs::write(dir.join("connectors.yaml"), CONNECTORS).unwrap();
    std::fs::write(dir.join("mcp.yaml"), mcp).unwrap();
    std::fs::write(dir.join("notifications.yaml"), notifications).unwrap();
    dir
}

#[track_caller]
fn refused(notifications: &str, expected: &str) {
    refused_with(MCP, notifications, expected);
}

#[track_caller]
fn refused_with(mcp: &str, notifications: &str, expected: &str) {
    match load_metadata_dir(&deployment(mcp, notifications)) {
        Err(LoadError::Notifications { message, path }) => {
            assert!(path.ends_with("notifications.yaml"), "{path:?}");
            assert!(
                message.contains(expected),
                "expected: {expected}\nsaid: {message}"
            );
        }
        other => panic!("expected a notifications refusal, got {other:?}"),
    }
}

#[test]
fn a_complete_declaration_loads() {
    let metadata = load_metadata_dir(&deployment(MCP, GOOD)).expect("loads");
    let declared = metadata.notifications.expect("declared");
    assert_eq!(declared.channels.len(), 1);
    assert_eq!(declared.notify.len(), 4);
    assert_eq!(declared.notify[0].to.named(), Some(RecipientSet::Deciders));
    assert_eq!(
        declared.notify[3].to,
        NotificationRecipients::Roles(RoleRecipients {
            roles: vec!["operator".to_string()]
        })
    );
    assert_eq!(
        donat_metadata::notifications::notification_source(
            &load_metadata_dir(&deployment(MCP, GOOD)).unwrap()
        ),
        Some("default")
    );
}

#[test]
fn an_unknown_event_is_refused_by_name() {
    refused(
        "channels: [{ name: telegram, connector: workspace_bot, bot_username: workspace_bot }]\nnotify:\n  - { on: row.inserted, to: { roles: [staff] }, via: [telegram] }\nlink_base: https://x.example.com\n",
        "notify[0]: `row.inserted` is not an event a notification is sent on",
    );
}

#[test]
fn a_recipient_set_must_fit_its_event() {
    let channel =
        "channels: [{ name: telegram, connector: workspace_bot, bot_username: workspace_bot }]\n";
    refused(
        &format!(
            "{channel}notify:\n  - {{ on: approval.decided, to: deciders, via: [telegram] }}\n"
        ),
        "notify[0] (approval.decided): to: deciders is only for `approval.requested`",
    );
    refused(
        &format!(
            "{channel}notify:\n  - {{ on: approval.requested, to: requester, via: [telegram] }}\n"
        ),
        "notify[0] (approval.requested): to: requester is only for `approval.decided`",
    );
    refused(
        &format!(
            "{channel}notify:\n  - {{ on: approval.requested, to: readers, via: [telegram] }}\n"
        ),
        "notify[0] (approval.requested): to: readers is only for `question.unanswered`",
    );
    refused(
        &format!(
            "{channel}notify:\n  - {{ on: approval.requested, to: everybody, via: [telegram] }}\n"
        ),
        "notify[0] (approval.requested): to `everybody` is not a recipient set",
    );
}

#[test]
fn a_role_and_a_channel_must_be_declared() {
    let channel =
        "channels: [{ name: telegram, connector: workspace_bot, bot_username: workspace_bot }]\n";
    refused(
        &format!(
            "{channel}notify:\n  - {{ on: approval.decided, to: {{ roles: [ghost] }}, via: [telegram] }}\n"
        ),
        "notify[0] (approval.decided): role `ghost` holds no permission anywhere in this deployment",
    );
    refused(
        &format!("{channel}notify:\n  - {{ on: approval.decided, to: requester, via: [mail] }}\n"),
        "notify[0] (approval.decided): channel `mail` is not declared in notifications.channels",
    );
    refused(
        &format!("{channel}readers: [ghost]\n"),
        "notifications.readers names `ghost`",
    );
}

#[test]
fn a_channel_needs_a_connector_that_can_notify() {
    refused(
        "channels: [{ name: telegram, connector: missing_bot, bot_username: workspace_bot }]\n",
        "channel `telegram` names connector `missing_bot`, which connectors.yaml does not declare",
    );
    refused(
        "channels: [{ name: crm, connector: crm }]\n",
        "channel `crm` names connector `crm`, a `http` instance; a channel's connector must be one that can notify",
    );
    refused(
        "channels: [{ name: quiet, connector: quiet_bot, bot_username: quiet_bot }]\n",
        "channel `quiet` sends through `message.send`, which connector `quiet_bot` does not declare in its operations",
    );
    refused(
        "channels: [{ name: telegram, connector: workspace_bot }]\n",
        "channel `telegram` is a Telegram channel and needs bot_username",
    );
}

#[test]
fn a_process_names_a_declared_process_on_its_own_event() {
    let channel =
        "channels: [{ name: telegram, connector: workspace_bot, bot_username: workspace_bot }]\n";
    refused(
        &format!(
            "{channel}notify:\n  - {{ on: process.failed, process: refund_order, to: {{ roles: [operator] }}, via: [telegram] }}\n"
        ),
        "notify[0] (process.failed): process `refund_order` is not declared in flows.yaml",
    );
    refused(
        &format!(
            "{channel}notify:\n  - {{ on: approval.decided, process: refund_order, to: requester, via: [telegram] }}\n"
        ),
        "notify[0] (approval.decided): process `refund_order` is only for `process.failed`",
    );
}

#[test]
fn deciders_need_a_supervised_tool_and_readers_need_the_block() {
    let unsupervised = "table_tools:
  - table: { schema: public, name: item }
    operations:
      - { operation: insert, name: add_item, description: Add an item., permissions: [staff] }
";
    let channel =
        "channels: [{ name: telegram, connector: workspace_bot, bot_username: workspace_bot }]\n";
    refused_with(
        unsupervised,
        &format!(
            "{channel}notify:\n  - {{ on: approval.requested, to: deciders, via: [telegram] }}\n"
        ),
        "notify[0] (approval.requested): to: deciders, and no published tool declares approval:",
    );
    refused_with(
        unsupervised,
        &format!(
            "{channel}notify:\n  - {{ on: question.unanswered, to: readers, via: [telegram] }}\n"
        ),
        "notify[0] (question.unanswered): to: readers needs context.unanswered in mcp.yaml",
    );
}

#[test]
fn a_link_base_is_an_address() {
    refused(
        "link_base: workspace.example.com\n",
        "notifications.link_base `workspace.example.com` must be an absolute http(s) address",
    );
}

#[test]
fn a_published_tool_may_not_take_a_notification_tool_name() {
    let mcp = "table_tools:
  - table: { schema: public, name: item }
    operations:
      - { operation: query, name: notification_channels, description: Items., permissions: [staff] }
";
    match load_metadata_dir(&deployment(mcp, "")) {
        Err(LoadError::Mcp { message, .. }) => assert!(
            message.contains("tool name `notification_channels` is reserved"),
            "{message}"
        ),
        other => panic!("expected an mcp refusal, got {other:?}"),
    }
}

#[test]
fn two_directories_cannot_both_declare_notifications() {
    let base = deployment(MCP, GOOD);
    let overlay = std::env::temp_dir().join(format!(
        "donat_metadata_notifications_overlay_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&overlay);
    std::fs::create_dir_all(&overlay).unwrap();
    std::fs::write(overlay.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(
        overlay.join("extends.yaml"),
        format!("extends:\n  - path: {}\n", base.display()),
    )
    .unwrap();
    // Composed from the base alone, the overlay serves the base's file.
    let composed = load_metadata_dir(&overlay).expect("composes");
    assert!(composed.notifications.is_some());
    std::fs::write(overlay.join("notifications.yaml"), "readers: [manager]\n").unwrap();
    let error = load_metadata_dir(&overlay).expect_err("refused");
    assert!(
        error
            .to_string()
            .contains("both directories declare notifications"),
        "{error}"
    );
}

#[test]
fn an_engine_notification_table_is_never_tracked() {
    let dir = deployment(MCP, GOOD);
    std::fs::write(
        dir.join("databases/databases.yaml"),
        format!("{DATABASES}    - table: {{ schema: donat, name: notification_binding }}\n"),
    )
    .unwrap();
    match load_metadata_dir(&dir) {
        Err(LoadError::Mcp { message, .. }) => assert!(
            message.contains("table `donat.notification_binding` is tracked in source `default`"),
            "{message}"
        ),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_key_beside_roles_is_refused_not_ignored() {
    let error = load_metadata_dir(&deployment(
        MCP,
        "channels: [{ name: telegram, connector: workspace_bot, bot_username: workspace_bot }]\nnotify:\n  - { on: approval.decided, to: { roles: [operator], rols: [manager] }, via: [telegram] }\nlink_base: https://x.example.com\n",
    ))
    .expect_err("an unknown key is refused");
    assert!(matches!(error, LoadError::Yaml { .. }), "{error:?}");
}
