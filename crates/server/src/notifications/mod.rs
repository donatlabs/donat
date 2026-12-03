//! Notifications (spec 023, ADR api-surfaces/038): the engine tells the people
//! of a deployment what waits for them, through a channel they bound.
//!
//! `notifications.yaml` declares channels — connector instances whose module
//! can send a message — and rules: on which of four engine events, to whom,
//! through which channels. A person is reached only at an address they bound
//! themselves: a signed-in session asks for a one-time code
//! (`connect_notification_channel`), the person sends it back through the
//! channel (`/start <code>` to the bot), and the engine keeps the chat for the
//! session's person, role and tenant ([`bind`]).
//!
//! An event writes one delivery row per recipient and channel in the
//! transaction that makes it true — the approval kept or decided, the question
//! kept, the process instance failed — with one fixed statement per event,
//! every value a parameter. Recipients are bindings of the event's tenant
//! whose role the rule admits; deciders are never the person who asked. What a
//! row says is a notice and a link into the panel, never the item's content: a
//! message leaves the deployment for a third party's servers.
//!
//! A drainable loop ([`send`]) sends what is due through the connector
//! registry and records what came of it: `sent`, `failed` (refused, with the
//! provider's status), or `unknown` — a send that was started and whose
//! outcome is not known, which is never sent again. Deliveries are kept 30
//! days.

use std::collections::{BTreeSet, HashMap};

use donat_catalog::Catalog;
use donat_metadata::Metadata;
use donat_metadata::notifications::{
    APPROVAL_DECIDED, APPROVAL_REQUESTED, NOTIFICATION_TABLE_SCHEMA, NOTIFICATION_TABLES,
    NotificationsMetadata, PROCESS_FAILED, QUESTION_UNANSWERED, RecipientSet, notification_source,
};
use donat_schema::Session;
use tokio_postgres::GenericClient;
use tokio_postgres::types::ToSql;
use uuid::Uuid;

use crate::mcp::tenant_gate::ServingGate;
use crate::state::{Engine, SharedState, SourceRuntime};

mod bind;
mod send;
mod tools;

pub(crate) use bind::receive as receive_binding;
pub use send::spawn;
pub(crate) use tools::{call, tool_defs};

/// What a claim that is present and says nothing becomes in a session.
const NULL_CLAIM: &str = "null";

/// `(role, channel)` pairs, as two parallel lists — the shape the statements
/// take them in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Pairs {
    roles: Vec<String>,
    channels: Vec<String>,
}

impl Pairs {
    fn push(&mut self, role: &str, channel: &str) {
        if !self
            .roles
            .iter()
            .zip(&self.channels)
            .any(|(known_role, known_channel)| known_role == role && known_channel == channel)
        {
            self.roles.push(role.to_string());
            self.channels.push(channel.to_string());
        }
    }

    fn is_empty(&self) -> bool {
        self.roles.is_empty()
    }
}

/// The rules of one approval event, compiled.
#[derive(Debug, Default)]
struct ApprovalRules {
    /// The channels `to: deciders` (requested) or `to: requester` (decided)
    /// sends through.
    named: Vec<String>,
    /// `to: { roles }`, each role with each channel of its rule.
    roles: Pairs,
}

/// One `process.failed` rule, compiled: the process it is about (`''` for
/// every process) with each role and channel.
#[derive(Debug, Default)]
struct ProcessRules {
    processes: Vec<String>,
    roles: Vec<String>,
    channels: Vec<String>,
}

/// The fixed statements, written once when the engine compiles its state.
#[derive(Debug)]
struct Statements {
    approval_requested: String,
    approval_decided: String,
    question: String,
    process: String,
    connect: String,
    disconnect: String,
    bound: String,
    deliveries: String,
}

/// What the snapshot does with notifications, decided when the engine
/// compiled its state. Nothing without `notifications.yaml`.
pub(crate) struct NotificationStore {
    /// The Postgres source whose database holds the tables.
    pub(crate) source: String,
    pub(crate) declared: NotificationsMetadata,
    /// The session variable that names a person, as a session spells it:
    /// `approvals.subject`, so that a requester's binding is found by the name
    /// their request is kept under.
    subject: String,
    /// The registry statuses a tenant is served in, with tenancy.
    serving: Option<Vec<String>>,
    requested: ApprovalRules,
    decided: ApprovalRules,
    failed: ProcessRules,
    unanswered: Pairs,
    /// Every role a rule could reach: the roles given the binding tools.
    recipients: BTreeSet<String>,
    statements: Statements,
}

impl std::fmt::Debug for NotificationStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotificationStore")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// `select … as tenant`: the tenant of parameter `tenant` — through the
/// serving gate in a tenanted deployment, as itself (`''`) otherwise.
fn caller(gate: Option<&ServingGate>, tenant: u8, statuses: u8) -> String {
    match gate {
        Some(gate) => gate.served_key(tenant, statuses, "    "),
        None => format!("select ${tenant}::text as tenant"),
    }
}

/// A `timestamptz` column as the tools show a time: UTC, to the second.
fn utc(column: &str) -> String {
    format!("to_char({column} at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
}

/// The rows every event statement inserts from: `e` is the event — its item,
/// tenant, the person and role who asked (null where nobody did), what the
/// message says and the panel path it links to. `$1` the event, `$2` `$3`
/// decider pairs (never the person who asked), `$4` `$5` role pairs, `$6` the
/// requester's channels.
fn deliver_statement(event: &str) -> String {
    format!(
        "\
insert into donat.notification_delivery
       (event, item, channel, binding_id, recipient_subject, recipient_role, tenant, body, link)
select $1::text, e.item, b.channel, b.id, b.subject, b.role, b.tenant, e.body, e.link
  from ({event}) e
  join donat.notification_binding b on b.tenant = e.tenant
 where ((b.role, b.channel) in (select * from unnest($2::text[], $3::text[]))
        and b.subject is distinct from e.requester_subject)
    or (b.role, b.channel) in (select * from unnest($4::text[], $5::text[]))
    or (b.subject = e.requester_subject and b.role = e.requester_role
        and b.channel = any($6::text[]))
on conflict (event, item, binding_id) do nothing"
    )
}

/// Who asked, as a message names them: their display name where the engine
/// keeps one, else the name their request is kept under.
fn display(requester: &str, people: bool) -> String {
    if people {
        format!(
            "coalesce((select nullif(btrim(u.user_alias), '') from donat.auth_user u where u.user_id = {requester} limit 1), {requester})"
        )
    } else {
        requester.to_string()
    }
}

/// `approval.requested`: `$7` the request, `$8` the tool's title.
fn approval_requested_statement(people: bool) -> String {
    deliver_statement(&format!(
        "\
select r.id::text as item, r.tenant, r.requester_subject, r.requester_role,
       {who} || ' asks to run ' || $8::text || '. Decide:' as body,
       '/approvals?request=' || r.id::text as link
  from donat.approval_request r
 where r.id = $7::uuid",
        who = display("r.requester_subject", people),
    ))
}

/// `approval.decided`: `$7` the request, `$8` the tool's title, `$9` what it
/// came to — approved, rejected or failed.
fn approval_decided_statement() -> String {
    deliver_statement(
        "\
select r.id::text as item, r.tenant, r.requester_subject, r.requester_role,
       'Your request to run ' || $8::text || ' was ' || $9::text || '.' as body,
       '/approvals?request=' || r.id::text as link
  from donat.approval_request r
 where r.id = $7::uuid",
    )
}

/// `question.unanswered`: `$7` the question. Its text is never in the
/// message; why it went unanswered is.
fn question_statement() -> String {
    deliver_statement(
        "\
select q.id::text as item, q.tenant, q.subject as requester_subject, q.role as requester_role,
       'A question went unanswered (' || q.reason || ').' as body,
       '/questions/' || q.id::text as link
  from donat.unanswered_question q
 where q.id = $7::uuid",
    )
}

/// `process.failed`: `$1` the event, `$2` `$3` `$4` the rules as process
/// (`''` for every process), role and channel, `$5` the source, `$6` the
/// instance. The tenant is the one the instance started in, as the registry
/// spells it.
fn process_statement(tenant: &str) -> String {
    format!(
        "\
insert into donat.notification_delivery
       (event, item, channel, binding_id, recipient_subject, recipient_role, tenant, body, link)
select $1::text, e.item, b.channel, b.id, b.subject, b.role, b.tenant, e.body, e.link
  from (select i.id::text as item, i.process_name, {tenant} as tenant,
               i.process_name || ' ' || i.id::text || ' failed in ' || i.current_state || '.' as body,
               '/processes/' || i.id::text as link
          from donat.process_instances i
         where i.source_name = $5::text and i.id = $6::uuid) e
  join donat.notification_binding b on b.tenant = e.tenant
 where (b.role, b.channel) in (
        select t.role, t.channel
          from unnest($2::text[], $3::text[], $4::text[]) as t(process, role, channel)
         where t.process = '' or t.process = e.process_name)
on conflict (event, item, binding_id) do nothing"
    )
}

/// The tenant a process instance started in: the tenant variable of its
/// caller session, as the registry spells it.
fn instance_tenant(gate: Option<&ServingGate>, variable: Option<&str>) -> String {
    match (gate, variable) {
        (Some(gate), Some(variable)) => gate.registry_spelling(&format!(
            "(i.caller_session_json ->> '{}')",
            variable.replace('\'', "''")
        )),
        _ => "''".to_string(),
    }
}

/// `connect_notification_channel`: `$1` the code, `$2` the channel, `$3` the
/// person, `$4` the role, `$5` the tenant claim and, with a gate, `$6` the
/// serving statuses. Only the code's hash is kept.
fn connect_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
with c as (
    {caller}
)
insert into donat.notification_code (code_hash, channel, subject, role, tenant, expires_at)
select sha256(convert_to($1::text, 'UTF8')), $2::text, $3::text, $4::text, c.tenant,
       now() + interval '10 minutes'
  from c
returning {expires} as expires_at",
        caller = caller(gate, 5, 6),
        expires = utc("expires_at"),
    )
}

/// `disconnect_notification_channel`: `$1` the channel, `$2` the person, `$3`
/// the role, `$4` the tenant claim, `$5` the serving statuses with a gate.
fn disconnect_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
with c as (
    {caller}
)
delete from donat.notification_binding b
 using c
 where b.channel = $1::text and b.subject = $2::text and b.role = $3::text
   and b.tenant = c.tenant
returning b.id",
        caller = caller(gate, 4, 5),
    )
}

/// `notification_channels`: the channels the person bound at this role in
/// this tenant. `$1` the person, `$2` the role, `$3` the tenant claim, `$4`
/// the serving statuses with a gate.
fn bound_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
with c as (
    {caller}
)
select b.channel, {since} as connected_at
  from donat.notification_binding b, c
 where b.subject = $1::text and b.role = $2::text and b.tenant = c.tenant",
        caller = caller(gate, 3, 4),
        since = utc("b.created_at"),
    )
}

/// `list_notification_deliveries`: a tenant's deliveries, newest first, never
/// an address. `$1` the tenant claim, `$2` one status or null, `$3` one event
/// or null, `$4` the most rows, `$5` `$6` the cursor — the time in
/// microseconds and the id of the last row a previous page read, or nulls —
/// and with a gate `$7` the serving statuses.
fn deliveries_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
with c as (
    {caller}
)
select d.id, d.event, d.item, d.channel, d.recipient_subject, d.recipient_role, d.status,
       d.attempts, d.provider_status, {created} as created_at, {updated} as updated_at,
       (extract(epoch from d.created_at) * 1000000)::bigint as created_us
  from donat.notification_delivery d, c
 where d.tenant = c.tenant
   and ($2::text is null or d.status = $2::text)
   and ($3::text is null or d.event = $3::text)
   and ($5::bigint is null
        or (d.created_at, d.id) < (timestamptz 'epoch' + $5::bigint * interval '1 microsecond',
                                   $6::uuid))
 order by d.created_at desc, d.id desc
 limit $4::bigint",
        caller = caller(gate, 1, 7),
        created = utc("d.created_at"),
        updated = utc("d.updated_at"),
    )
}

/// Why the deployment cannot keep the notifications it declares, if it
/// cannot: what `donat validate` reports and the boot refuses.
pub(crate) fn problem(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    supervision: &crate::mcp::SupervisionCatalog,
) -> Option<String> {
    NotificationStore::compile(metadata, catalogs, supervision).err()
}

/// Why `notifications.yaml` cannot be served at all with this way of signing
/// people in: every message carries a link, and with no `link_base` the link
/// starts at the engine's own login address.
pub fn boot_problem(metadata: &Metadata, auth: Option<&crate::auth::AuthConfig>) -> Option<String> {
    let declared = metadata.notifications.as_ref()?;
    (!declared.notify.is_empty() && declared.link_base.is_none() && auth.is_none()).then(|| {
        "notifications.yaml declares rules and no link_base, and the engine's own login is off: every message links to the panel, so set link_base or DONAT_AUTH_PUBLIC_URL".to_string()
    })
}

/// What `donat validate` says about `notifications.yaml` without refusing it.
///
/// A process instance carries no tenant of its own: the tenant it belongs to
/// is the one its caller session carries. In a tenanted deployment an instance
/// started with no caller session — by a schedule, or by a start that names a
/// fixed role and no person — belongs to no tenant, and its failure reaches
/// nobody, since every binding is in a tenant.
pub fn advisories(metadata: &Metadata) -> Vec<String> {
    let Some(declared) = &metadata.notifications else {
        return Vec::new();
    };
    if metadata.tenancy.is_none() {
        return Vec::new();
    }
    declared
        .notify
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.on == PROCESS_FAILED)
        .map(|(index, rule)| {
            format!(
                "warning: $.notifications: notify[{index}] ({PROCESS_FAILED}) in a tenanted deployment tells of an instance in the tenant its caller session carries; an instance started with no caller session (a cron trigger, a start as a fixed role) belongs to no tenant, and its failure reaches nobody{}",
                rule.process
                    .as_ref()
                    .map(|process| format!(" (process `{process}`)"))
                    .unwrap_or_default()
            )
        })
        .collect()
}

impl NotificationStore {
    /// The store of the deployment's notifications, or nothing when it
    /// declares no `notifications.yaml` or the source's database was not read
    /// — a `donat validate` of another source.
    pub(crate) fn compile(
        metadata: &Metadata,
        catalogs: &HashMap<String, Catalog>,
        supervision: &crate::mcp::SupervisionCatalog,
    ) -> Result<Option<Self>, String> {
        let Some(declared) = metadata.notifications.as_ref() else {
            return Ok(None);
        };
        let Some(source) = notification_source(metadata) else {
            return Ok(None);
        };
        let Some(catalog) = catalogs.get(source) else {
            return Ok(None);
        };
        if let Some(missing) = NOTIFICATION_TABLES
            .iter()
            .find(|table| catalog.table(NOTIFICATION_TABLE_SCHEMA, table).is_none())
        {
            return Err(format!(
                "notifications.yaml needs {NOTIFICATION_TABLE_SCHEMA}.{missing} in source `{source}`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
            ));
        }
        // Each event is written in the transaction that makes it true, so it
        // must be kept in the database the deliveries are.
        let elsewhere = |at: &str, what: &str, other: &str| {
            format!(
                "{at}: {what} kept in source `{other}`, and notifications in source `{source}`; a notice is written in the same transaction as its event, so both must be one database: set notifications.source to `{other}`"
            )
        };
        for (index, rule) in declared.notify.iter().enumerate() {
            let at = format!("notify[{index}] ({})", rule.on);
            match rule.on.as_str() {
                APPROVAL_REQUESTED | APPROVAL_DECIDED => {
                    if let Some(other) = supervision.store_source()
                        && other != source
                    {
                        return Err(elsewhere(&at, "calls waiting for approval are", other));
                    }
                }
                QUESTION_UNANSWERED => {
                    if let Some(other) = donat_metadata::unanswered::unanswered_source(metadata)
                        && other != source
                    {
                        return Err(elsewhere(&at, "unanswered questions are", other));
                    }
                }
                PROCESS_FAILED => {
                    if let Some(process) = metadata.processes.iter().find(|process| {
                        process.source != source
                            && rule
                                .process
                                .as_ref()
                                .is_none_or(|name| *name == process.name)
                    }) {
                        return Err(elsewhere(
                            &at,
                            &format!("instances of process `{}` are", process.name),
                            &process.source,
                        ));
                    }
                }
                _ => {}
            }
        }
        if declared.notify.iter().any(|rule| rule.on == PROCESS_FAILED)
            && catalog.table("donat", "process_instances").is_none()
        {
            return Err(format!(
                "notifications.yaml tells of failed processes, and source `{source}` has no donat.process_instances, which the engine's migrations create"
            ));
        }
        let gate = metadata
            .tenancy
            .as_ref()
            .map(|tenancy| ServingGate::resolve(tenancy, catalog))
            .transpose()?;
        let gate = gate.as_ref();
        let people = catalog.table("donat", "auth_user").is_some();
        let tenant_variable = metadata.tenancy.as_ref().map(|t| t.variable_key());

        let declared_roles = donat_metadata::declared_roles(metadata);
        let mut requested = ApprovalRules::default();
        let mut decided = ApprovalRules::default();
        let mut failed = ProcessRules::default();
        let mut unanswered = Pairs::default();
        let mut recipients = BTreeSet::new();
        for rule in &declared.notify {
            match (&rule.to, rule.to.named()) {
                (
                    donat_metadata::notifications::NotificationRecipients::Roles(
                        donat_metadata::notifications::RoleRecipients { roles },
                    ),
                    _,
                ) => {
                    recipients.extend(roles.iter().cloned());
                    for role in roles {
                        for channel in &rule.via {
                            match rule.on.as_str() {
                                APPROVAL_REQUESTED => requested.roles.push(role, channel),
                                APPROVAL_DECIDED => decided.roles.push(role, channel),
                                QUESTION_UNANSWERED => unanswered.push(role, channel),
                                PROCESS_FAILED => {
                                    failed
                                        .processes
                                        .push(rule.process.clone().unwrap_or_default());
                                    failed.roles.push(role.clone());
                                    failed.channels.push(channel.clone());
                                }
                                _ => {}
                            }
                        }
                    }
                }
                (_, Some(RecipientSet::Deciders | RecipientSet::Requester)) => {
                    let target = match rule.on.as_str() {
                        APPROVAL_REQUESTED => Some(&mut requested),
                        APPROVAL_DECIDED => Some(&mut decided),
                        _ => None,
                    };
                    if let Some(target) = target {
                        for channel in &rule.via {
                            if !target.named.contains(channel) {
                                target.named.push(channel.clone());
                            }
                        }
                    }
                    let deciders = rule.to.named() == Some(RecipientSet::Deciders);
                    recipients.extend(
                        declared_roles
                            .iter()
                            .filter(|role| {
                                if deciders {
                                    supervision.decides(metadata, role)
                                } else {
                                    supervision.asks(metadata, role)
                                }
                            })
                            .cloned(),
                    );
                }
                (_, Some(RecipientSet::Readers)) => {
                    if let Some(block) = donat_metadata::unanswered::declared(metadata) {
                        for reader in &block.readers {
                            recipients.insert(reader.clone());
                            for channel in &rule.via {
                                unanswered.push(reader, channel);
                            }
                        }
                    }
                }
                (_, None) => {}
            }
        }
        let subject = metadata
            .mcp
            .approvals
            .as_ref()
            .map_or(
                donat_metadata::supervision::DEFAULT_APPROVALS_SUBJECT,
                |approvals| approvals.subject.as_str(),
            )
            .to_ascii_lowercase();
        Ok(Some(Self {
            source: source.to_string(),
            declared: declared.clone(),
            subject,
            serving: metadata
                .tenancy
                .as_ref()
                .map(|tenancy| tenancy.registry.status.serving.clone()),
            requested,
            decided,
            failed,
            unanswered,
            recipients,
            statements: Statements {
                approval_requested: approval_requested_statement(people),
                approval_decided: approval_decided_statement(),
                question: question_statement(),
                process: process_statement(&instance_tenant(gate, tenant_variable.as_deref())),
                connect: connect_statement(gate),
                disconnect: disconnect_statement(gate),
                bound: bound_statement(gate),
                deliveries: deliveries_statement(gate),
            },
        }))
    }

    /// The person a session speaks for, when it says.
    fn subject_of<'a>(&self, session: &'a Session) -> Option<&'a str> {
        session
            .var(&self.subject)
            .filter(|subject| !subject.is_empty() && *subject != NULL_CLAIM)
    }

    /// Whether some rule could reach `role`: such a role binds.
    pub(crate) fn reaches(&self, role: &str) -> bool {
        self.recipients.contains(role)
    }

    fn pool<'a>(&self, engine: &'a Engine) -> Result<&'a deadpool_postgres::Pool, String> {
        pool_of(engine, &self.source)
    }

    /// Whether any rule tells of failed processes.
    pub(crate) fn tells_failures(&self) -> bool {
        !self.failed.roles.is_empty()
    }
}

fn pool_of<'a>(engine: &'a Engine, source: &str) -> Result<&'a deadpool_postgres::Pool, String> {
    match engine.runtimes.get(source) {
        Some(SourceRuntime::Postgres { pool, .. }) => Ok(pool),
        _ => Err(format!("source `{source}` has no Postgres pool")),
    }
}

/// The title a tool is named by in a message: its declared title, else its
/// name.
fn tool_title(metadata: &Metadata, tool: &str) -> String {
    metadata
        .mcp
        .tools
        .iter()
        .find(|saved| saved.name == tool)
        .and_then(|saved| saved.title.clone())
        .unwrap_or_else(|| tool.to_string())
}

/// What a decided call came to, as its requester is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Approved,
    Rejected,
    Failed,
}

impl Decision {
    fn word(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Failed => "failed",
        }
    }
}

/// The requester's channels and the role pairs, as statement parameters.
async fn deliver<C: GenericClient + Sync>(
    client: &C,
    statement: &str,
    event: &str,
    deciders: &Pairs,
    roles: &Pairs,
    requester: &[String],
    rest: &[&(dyn ToSql + Sync)],
) -> Result<u64, tokio_postgres::Error> {
    if deciders.is_empty() && roles.is_empty() && requester.is_empty() {
        return Ok(0);
    }
    let mut values: Vec<&(dyn ToSql + Sync)> = vec![
        &event,
        &deciders.roles,
        &deciders.channels,
        &roles.roles,
        &roles.channels,
        &requester,
    ];
    values.extend_from_slice(rest);
    client.execute(statement, &values).await
}

/// A call waits for a decision: its deciders are told, in the transaction
/// that keeps it. Nothing without a rule.
pub(crate) async fn approval_requested<C: GenericClient + Sync>(
    engine: &Engine,
    client: &C,
    id: Uuid,
    tool: &str,
    requester_role: &str,
) -> Result<u64, tokio_postgres::Error> {
    let Some(store) = &engine.notifications else {
        return Ok(0);
    };
    let mut deciders = Pairs::default();
    if !store.requested.named.is_empty() {
        for role in engine.mcp_supervision.deciders_of(tool, requester_role) {
            for channel in &store.requested.named {
                deciders.push(&role, channel);
            }
        }
    }
    // A role a rule names is told of the waiting call too — but, like a
    // decider, never the person who asked: they know.
    for (role, channel) in store
        .requested
        .roles
        .roles
        .iter()
        .zip(&store.requested.roles.channels)
    {
        deciders.push(role, channel);
    }
    let title = tool_title(&engine.metadata, tool);
    deliver(
        client,
        &store.statements.approval_requested,
        APPROVAL_REQUESTED,
        &deciders,
        &Pairs::default(),
        &[],
        &[&id, &title],
    )
    .await
}

/// A waiting call was decided: the person who asked is told, in the
/// transaction that records the decision. Nothing without a rule.
pub(crate) async fn approval_decided<C: GenericClient + Sync>(
    engine: &Engine,
    client: &C,
    id: Uuid,
    tool: &str,
    decision: Decision,
) -> Result<u64, tokio_postgres::Error> {
    let Some(store) = &engine.notifications else {
        return Ok(0);
    };
    let title = tool_title(&engine.metadata, tool);
    let word = decision.word();
    deliver(
        client,
        &store.statements.approval_decided,
        APPROVAL_DECIDED,
        &Pairs::default(),
        &store.decided.roles,
        &store.decided.named,
        &[&id, &title, &word],
    )
    .await
}

/// Whether deciding a call tells anybody: the caller opens a transaction for
/// the decision only then.
pub(crate) fn tells_decisions(engine: &Engine) -> bool {
    engine
        .notifications
        .as_ref()
        .is_some_and(|store| !store.decided.named.is_empty() || !store.decided.roles.is_empty())
}

/// Whether keeping a question tells anybody.
pub(crate) fn tells_questions(engine: &Engine) -> bool {
    engine
        .notifications
        .as_ref()
        .is_some_and(|store| !store.unanswered.is_empty())
}

/// A question went unanswered: its readers are told, in the transaction that
/// keeps it. Nothing without a rule.
pub(crate) async fn question_unanswered<C: GenericClient + Sync>(
    engine: &Engine,
    client: &C,
    id: Uuid,
) -> Result<u64, tokio_postgres::Error> {
    let Some(store) = &engine.notifications else {
        return Ok(0);
    };
    // Readers and roles, never the person who reported it.
    deliver(
        client,
        &store.statements.question,
        QUESTION_UNANSWERED,
        &store.unanswered,
        &Pairs::default(),
        &[],
        &[&id],
    )
    .await
}

/// A process instance failed: the roles a rule names are told, in the
/// transaction that records the failure. Nothing without a rule.
pub(crate) async fn process_failed<C: GenericClient + Sync>(
    store: Option<&NotificationStore>,
    client: &C,
    source: &str,
    instance: Uuid,
) -> Result<u64, tokio_postgres::Error> {
    let Some(store) = store.filter(|store| store.tells_failures() && store.source == source) else {
        return Ok(0);
    };
    client
        .execute(
            &store.statements.process,
            &[
                &PROCESS_FAILED,
                &store.failed.processes,
                &store.failed.roles,
                &store.failed.channels,
                &source,
                &instance,
            ],
        )
        .await
}

/// The address every link in a message starts with: `link_base`, else the
/// engine's own login address.
pub(crate) fn link_base(state: &SharedState, store: &NotificationStore) -> Option<String> {
    store
        .declared
        .link_base
        .clone()
        .or_else(|| {
            state
                .auth
                .as_ref()
                .map(|auth| auth.config.public_url.clone())
        })
        .map(|base| base.trim_end_matches('/').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_event_statements() {
        insta::assert_snapshot!(
            "notify_approval_requested",
            approval_requested_statement(true)
        );
        insta::assert_snapshot!("notify_approval_decided", approval_decided_statement());
        insta::assert_snapshot!("notify_question", question_statement());
        insta::assert_snapshot!("notify_process", process_statement("''"));
    }

    #[test]
    fn the_binding_statements_without_tenancy() {
        insta::assert_snapshot!("notify_connect", connect_statement(None));
        insta::assert_snapshot!("notify_disconnect", disconnect_statement(None));
        insta::assert_snapshot!("notify_bound", bound_statement(None));
        insta::assert_snapshot!("notify_deliveries", deliveries_statement(None));
    }

    #[test]
    fn a_failure_rule_in_a_tenanted_deployment_is_an_advisory() {
        let mut metadata: Metadata =
            serde_json::from_value(serde_json::json!({ "version": 3, "sources": [] }))
                .expect("metadata");
        metadata.notifications = Some(
            serde_json::from_value(serde_json::json!({
                "notify": [
                    { "on": "process.failed", "process": "refund_order", "to": { "roles": ["operator"] }, "via": ["telegram"] },
                    { "on": "approval.decided", "to": "requester", "via": ["telegram"] }
                ]
            }))
            .expect("notifications"),
        );
        assert!(advisories(&metadata).is_empty(), "no tenancy, no advisory");
        metadata.tenancy = Some(
            serde_yaml::from_str(
                "source: default\nvariable: X-Donat-Tenant-Id\nkey: tenant_id\nregistry:\n  table: { schema: public, name: store }\n  key: id\n  status: { column: status, serving: [active] }\n",
            )
            .expect("tenancy"),
        );
        let said = advisories(&metadata);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].starts_with(
                "warning: $.notifications: notify[0] (process.failed) in a tenanted deployment"
            ) && said[0].ends_with("(process `refund_order`)"),
            "{said:?}"
        );
    }

    #[test]
    fn a_pair_is_kept_once() {
        let mut pairs = Pairs::default();
        pairs.push("manager", "telegram");
        pairs.push("manager", "telegram");
        pairs.push("owner", "telegram");
        assert_eq!(pairs.roles, ["manager", "owner"]);
        assert_eq!(pairs.channels, ["telegram", "telegram"]);
    }
}
