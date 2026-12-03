//! `notifications.yaml`: which engine event tells whom, through which
//! connector (spec 023, ADR api-surfaces/038).
//!
//! Four engine events can be told: a call waiting for a decision, a call
//! decided, a process instance that failed, and a question an agent could
//! not answer. A rule names the event, who receives it — a recipient set that
//! fits the event, or roles — and the channels it goes through. A channel is a
//! connector instance whose module can send a message. Nobody's address is
//! written here: a person binds their own, signed in, and a recipient is a
//! binding whose role the rule admits and whose tenant is the event's.
//!
//! What only the declaration can say is checked here when metadata loads,
//! over the composition: an unknown event, a recipient set that does not fit
//! the event, an unknown role, channel, connector or process, a connector
//! that cannot notify. Where the engine keeps each event, and whether the
//! deployment has somewhere to put a link, are checked when the engine
//! compiles its state and by `donat validate`.

use serde::{Deserialize, Serialize};

use crate::types::Metadata;

/// A call is waiting for a decision.
pub const APPROVAL_REQUESTED: &str = "approval.requested";
/// A waiting call was approved (and made), rejected, or failed when it ran.
pub const APPROVAL_DECIDED: &str = "approval.decided";
/// A process instance ended in `failed`.
pub const PROCESS_FAILED: &str = "process.failed";
/// An agent reported a question it could not answer.
pub const QUESTION_UNANSWERED: &str = "question.unanswered";

/// Every event a rule may name, in the order a refusal lists them.
pub const NOTIFICATION_EVENTS: [&str; 4] = [
    APPROVAL_REQUESTED,
    APPROVAL_DECIDED,
    PROCESS_FAILED,
    QUESTION_UNANSWERED,
];

/// The connector modules a channel may be an instance of, each with the one
/// operation it sends a message with.
pub const NOTIFYING_MODULES: [(&str, &str); 1] = [("telegram", "message.send")];

/// The engine tool a person lists the deployment's channels with.
pub const NOTIFICATION_CHANNELS: &str = "notification_channels";
/// The engine tool a person asks for a one-time binding code with.
pub const CONNECT_NOTIFICATION_CHANNEL: &str = "connect_notification_channel";
/// The engine tool a person removes their own binding with.
pub const DISCONNECT_NOTIFICATION_CHANNEL: &str = "disconnect_notification_channel";
/// The engine tool a reader lists the deliveries of their tenant with.
pub const LIST_NOTIFICATION_DELIVERIES: &str = "list_notification_deliveries";

/// The engine's notification tools. Reserved whether or not this deployment
/// declares `notifications.yaml` yet.
pub const NOTIFICATION_TOOL_NAMES: [&str; 4] = [
    NOTIFICATION_CHANNELS,
    CONNECT_NOTIFICATION_CHANNEL,
    DISCONNECT_NOTIFICATION_CHANNEL,
    LIST_NOTIFICATION_DELIVERIES,
];

/// The schema of the engine's notification tables.
pub const NOTIFICATION_TABLE_SCHEMA: &str = "donat";
/// The engine's notification tables, created by its own migrations.
pub const NOTIFICATION_TABLES: [&str; 3] = [
    "notification_binding",
    "notification_code",
    "notification_delivery",
];

/// The source that holds the tables when neither `source` nor tenancy names
/// one.
pub const DEFAULT_NOTIFICATION_SOURCE: &str = "default";

/// Whether `name` is one of the engine's notification tools.
pub fn is_notification_tool_name(name: &str) -> bool {
    NOTIFICATION_TOOL_NAMES.contains(&name)
}

/// The whole `notifications.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationsMetadata {
    /// How the rules refer to the connectors they send through.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<NotificationChannel>,
    /// Which event tells whom, through which channels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notify: Vec<NotificationRule>,
    /// Where the panel is: every link a message carries starts here. Left
    /// out, the engine's own login address (`DONAT_AUTH_PUBLIC_URL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_base: Option<String>,
    /// The roles given `list_notification_deliveries`, named exactly. Each
    /// reads the deliveries of its own tenant — who was told what, through
    /// which channel, and how it went — never an address.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readers: Vec<String>,
    /// The Postgres source whose database holds the bindings and the
    /// deliveries. Left out, the tenanted source when the deployment declares
    /// tenancy, and `default` otherwise. Every event a rule names must be
    /// kept in the same database: a delivery is written in the transaction
    /// that makes its event true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl NotificationsMetadata {
    /// The channel named `name`.
    pub fn channel(&self, name: &str) -> Option<&NotificationChannel> {
        self.channels.iter().find(|channel| channel.name == name)
    }

    /// Whether `role` reads the deliveries, named exactly.
    pub fn reads(&self, role: &str) -> bool {
        self.readers.iter().any(|reader| reader == role)
    }
}

/// One channel: a name the rules use, over a connector instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationChannel {
    pub name: String,
    /// A connector instance of `connectors.yaml` whose module can notify.
    pub connector: String,
    /// The bot's username, without `@`: a Telegram channel's binding link is
    /// `https://t.me/<bot_username>?start=<code>`. Required for a Telegram
    /// channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_username: Option<String>,
}

/// One rule: an event, its recipients, its channels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationRule {
    /// One of [`NOTIFICATION_EVENTS`].
    pub on: String,
    /// With `process.failed` only: the one process whose failures are told.
    /// Left out, every process's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    pub to: NotificationRecipients,
    /// The channels the event is told through.
    #[serde(default)]
    pub via: Vec<String>,
}

/// Who a rule tells: a recipient set named by a word, or roles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NotificationRecipients {
    /// `deciders`, `requester` or `readers`.
    Named(String),
    /// `{ roles: [...] }`: the people of these roles, named exactly.
    Roles(RoleRecipients),
}

/// `{ roles: [...] }`, and nothing else: a misspelt key beside `roles` is
/// refused rather than ignored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleRecipients {
    pub roles: Vec<String>,
}

/// What a named recipient set means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientSet {
    /// The roles `approval.by` admits for the tool, never the requester.
    Deciders,
    /// The person who asked, at the role they asked as.
    Requester,
    /// The roles `context.unanswered.readers` names.
    Readers,
}

impl NotificationRecipients {
    /// The named set, when the rule names one this file knows.
    pub fn named(&self) -> Option<RecipientSet> {
        match self {
            Self::Named(name) => match name.as_str() {
                "deciders" => Some(RecipientSet::Deciders),
                "requester" => Some(RecipientSet::Requester),
                "readers" => Some(RecipientSet::Readers),
                _ => None,
            },
            Self::Roles(_) => None,
        }
    }
}

/// The source whose database holds the notification tables, or nothing when
/// the deployment declares no `notifications.yaml`.
pub fn notification_source(metadata: &Metadata) -> Option<&str> {
    let declared = metadata.notifications.as_ref()?;
    Some(match (&declared.source, &metadata.tenancy) {
        (Some(source), _) => source,
        (None, Some(tenancy)) => &tenancy.source,
        (None, None) => DEFAULT_NOTIFICATION_SOURCE,
    })
}

/// The module and send operation of a module that can notify.
pub fn notifying_module(module: &str) -> Option<&'static str> {
    NOTIFYING_MODULES
        .iter()
        .find(|(name, _)| *name == module)
        .map(|(_, operation)| *operation)
}

/// Why `notifications.yaml` cannot be served, each as a sentence naming what
/// is wrong; empty when it can. Judged over the composition.
pub fn problems(metadata: &Metadata) -> Vec<String> {
    let Some(declared) = &metadata.notifications else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    let roles = crate::roles::declared_roles(metadata);

    let mut seen = std::collections::BTreeSet::new();
    for channel in &declared.channels {
        if channel.name.trim().is_empty() {
            problems.push("notifications.channels: every channel needs a name".to_string());
            continue;
        }
        if !seen.insert(channel.name.as_str()) {
            problems.push(format!(
                "notifications.channels names `{}` twice",
                channel.name
            ));
        }
        let Some(instance) = metadata
            .connectors
            .iter()
            .find(|instance| instance.name == channel.connector)
        else {
            problems.push(format!(
                "channel `{}` names connector `{}`, which connectors.yaml does not declare",
                channel.name, channel.connector
            ));
            continue;
        };
        let Some(operation) = notifying_module(&instance.module) else {
            problems.push(format!(
                "channel `{}` names connector `{}`, a `{}` instance; a channel's connector must be one that can notify: {}",
                channel.name,
                channel.connector,
                instance.module,
                NOTIFYING_MODULES
                    .iter()
                    .map(|(module, _)| format!("`{module}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            continue;
        };
        if !instance
            .operations
            .iter()
            .any(|declared| declared.name == operation)
        {
            problems.push(format!(
                "channel `{}` sends through `{operation}`, which connector `{}` does not declare in its operations",
                channel.name, channel.connector
            ));
        }
        if instance.module == "telegram" {
            match channel.bot_username.as_deref() {
                None | Some("") => problems.push(format!(
                    "channel `{}` is a Telegram channel and needs bot_username: a person binds it by opening https://t.me/<bot_username>?start=<code>",
                    channel.name
                )),
                Some(username) if !is_bot_username(username) => problems.push(format!(
                    "channel `{}`: bot_username `{username}` is not a Telegram username (letters, digits and _, without @)",
                    channel.name
                )),
                Some(_) => {}
            }
        } else if channel.bot_username.is_some() {
            problems.push(format!(
                "channel `{}`: bot_username is for a Telegram channel",
                channel.name
            ));
        }
    }

    for (index, rule) in declared.notify.iter().enumerate() {
        let at = format!("notify[{index}]");
        if !NOTIFICATION_EVENTS.contains(&rule.on.as_str()) {
            problems.push(format!(
                "{at}: `{}` is not an event a notification is sent on; one of {}",
                rule.on,
                NOTIFICATION_EVENTS
                    .iter()
                    .map(|event| format!("`{event}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            continue;
        }
        match &rule.to {
            NotificationRecipients::Roles(RoleRecipients { roles: listed }) => {
                if listed.is_empty() {
                    problems.push(format!("{at} ({}): to.roles names no role", rule.on));
                }
                for role in listed {
                    if !roles.contains(role) {
                        problems.push(format!(
                            "{at} ({}): role `{role}` holds no permission anywhere in this deployment",
                            rule.on
                        ));
                    }
                }
            }
            NotificationRecipients::Named(name) => match rule.to.named() {
                None => problems.push(format!(
                    "{at} ({}): to `{name}` is not a recipient set; deciders, requester, readers or {{ roles: [...] }}",
                    rule.on
                )),
                Some(RecipientSet::Deciders) if rule.on != APPROVAL_REQUESTED => {
                    problems.push(format!(
                        "{at} ({}): to: deciders is only for `{APPROVAL_REQUESTED}`",
                        rule.on
                    ));
                }
                Some(RecipientSet::Requester) if rule.on != APPROVAL_DECIDED => {
                    problems.push(format!(
                        "{at} ({}): to: requester is only for `{APPROVAL_DECIDED}`",
                        rule.on
                    ));
                }
                Some(RecipientSet::Readers) if rule.on != QUESTION_UNANSWERED => {
                    problems.push(format!(
                        "{at} ({}): to: readers is only for `{QUESTION_UNANSWERED}`",
                        rule.on
                    ));
                }
                Some(RecipientSet::Deciders) => {
                    if crate::supervision::supervised_tools(&metadata.mcp)
                        .next()
                        .is_none()
                    {
                        problems.push(format!(
                            "{at} ({}): to: deciders, and no published tool declares approval:, so nobody decides anything",
                            rule.on
                        ));
                    }
                }
                Some(RecipientSet::Requester) => {
                    if crate::supervision::supervised_tools(&metadata.mcp)
                        .next()
                        .is_none()
                    {
                        problems.push(format!(
                            "{at} ({}): to: requester, and no published tool declares approval:, so no call is ever decided",
                            rule.on
                        ));
                    }
                }
                Some(RecipientSet::Readers) => {
                    if crate::unanswered::declared(metadata).is_none() {
                        problems.push(format!(
                            "{at} ({}): to: readers needs context.unanswered in mcp.yaml, which names them",
                            rule.on
                        ));
                    }
                }
            },
        }
        match (&rule.process, rule.on.as_str()) {
            (Some(process), PROCESS_FAILED) => {
                if !metadata
                    .processes
                    .iter()
                    .any(|known| &known.name == process)
                {
                    problems.push(format!(
                        "{at} ({}): process `{process}` is not declared in flows.yaml",
                        rule.on
                    ));
                }
            }
            (Some(process), _) => problems.push(format!(
                "{at} ({}): process `{process}` is only for `{PROCESS_FAILED}`",
                rule.on
            )),
            (None, _) => {}
        }
        if rule.on == PROCESS_FAILED && metadata.processes.is_empty() {
            problems.push(format!(
                "{at} ({}): no process is declared in flows.yaml, so none can fail",
                rule.on
            ));
        }
        if rule.via.is_empty() {
            problems.push(format!("{at} ({}): via names no channel", rule.on));
        }
        for channel in &rule.via {
            if declared.channel(channel).is_none() {
                problems.push(format!(
                    "{at} ({}): channel `{channel}` is not declared in notifications.channels",
                    rule.on
                ));
            }
        }
    }

    if !declared.channels.is_empty() && !metadata.mcp.is_configured() {
        problems.push(
            "notifications.channels need mcp.yaml: a person connects a channel through the engine's MCP tools, which are served where mcp.yaml is declared".to_string(),
        );
    }
    if let Some(link_base) = &declared.link_base
        && !is_link_base(link_base)
    {
        problems.push(format!(
            "notifications.link_base `{link_base}` must be an absolute http(s) address with no query or fragment"
        ));
    }
    for reader in &declared.readers {
        if !roles.contains(reader) {
            problems.push(format!(
                "notifications.readers names `{reader}`, which holds no permission anywhere in this deployment"
            ));
        }
    }
    if let Some(source) = &declared.source
        && !metadata.sources.iter().any(|known| &known.name == source)
    {
        problems.push(format!(
            "notifications.source `{source}` is not a source this deployment declares"
        ));
    }
    problems
}

/// A Telegram username: 5 to 32 letters, digits and underscores.
fn is_bot_username(value: &str) -> bool {
    (5..=32).contains(&value.len())
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

fn is_link_base(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    !rest.is_empty()
        && !rest.starts_with('/')
        && !value.contains(['?', '#', ' '])
        && !value.chars().any(char::is_control)
}

/// Why the deployment may not be served when it tracks one of the engine's
/// notification tables: it holds people's addresses, and only the engine
/// reads or writes it. Refused whether or not the file is declared.
pub(crate) fn tracked_notification_table(metadata: &Metadata) -> Option<String> {
    metadata.sources.iter().find_map(|source| {
        source
            .tables
            .iter()
            .find(|entry| {
                entry.table.schema() == NOTIFICATION_TABLE_SCHEMA
                    && NOTIFICATION_TABLES.contains(&entry.table.name())
            })
            .map(|entry| {
                format!(
                    "table `{NOTIFICATION_TABLE_SCHEMA}.{}` is tracked in source `{}`; it holds the addresses people bound and the notices they are owed, and only the engine reads or writes it: remove it from the source's tables",
                    entry.table.name(),
                    source.name
                )
            })
    })
}
