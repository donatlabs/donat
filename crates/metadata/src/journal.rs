//! The call journal: the `journal:` section of `mcp.yaml`.
//!
//! Where the section is declared, every call into the engine — a GraphQL
//! operation, a RESTified endpoint, an MCP `tools/call` — leaves one row in
//! `donat.call_log`, an engine table the engine's own migrations create: who
//! called (the role, the person, the tenant of the verified session, and the
//! session variables the deployment names), what (the tool, the endpoint, or
//! the GraphQL operation and its root fields), when, for how long, and with
//! what outcome. No argument and no result is kept.
//!
//! The section also publishes the engine's three journal tools to the roles
//! it names. Each role says whose calls it reads: `rows: own` is the caller's
//! own calls, `rows: shared` every call of the caller's tenant. The tenant is
//! applied to both, always. Nothing reaches the table any other way: tracking
//! it is refused.
//!
//! What only the declaration can say is checked here when metadata loads; the
//! table's presence in the source is checked when the engine compiles its
//! state and by `donat validate`.

use serde::{Deserialize, Serialize};

use crate::bounds::{UnboundedPolicy, UnboundedReason};
use crate::types::{McpMetadata, Metadata, SourceKind};

/// The engine tool a reader lists calls with.
pub const LIST_CALLS: &str = "list_calls";
/// The engine tool a reader counts calls with.
pub const CALL_TOTALS: &str = "call_totals";
/// The engine tool a reader learns what the deployment journals with.
pub const DESCRIBE_JOURNAL: &str = "describe_journal";

/// The engine's journal tools, in the order `tools/list` gives them. Reserved
/// whether or not this deployment keeps a journal yet.
pub const JOURNAL_TOOL_NAMES: [&str; 3] = [LIST_CALLS, CALL_TOTALS, DESCRIBE_JOURNAL];

/// The schema of the table the journal is kept in.
pub const JOURNAL_TABLE_SCHEMA: &str = "donat";
/// The table the journal is kept in, created by the engine's own migrations.
pub const JOURNAL_TABLE_NAME: &str = "call_log";

/// How many days a call is kept when `retention_days` does not say.
pub const DEFAULT_RETENTION_DAYS: u32 = 30;
/// The most days a call may be kept: ten years.
pub const MAX_RETENTION_DAYS: u32 = 3_650;
/// The most session variables one deployment records beside each call.
pub const MAX_RECORDED_VARIABLES: usize = 8;
/// The session variable that names a person when `journal.subject` does not
/// say otherwise: the one `context.store_query` defaults to.
pub const DEFAULT_JOURNAL_SUBJECT: &str = crate::knowledge::DEFAULT_STORE_SUBJECT;
/// The source that holds the journal when neither `journal.source` nor
/// tenancy names one.
pub const DEFAULT_JOURNAL_SOURCE: &str = "default";

/// The `journal:` section of `mcp.yaml`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct McpJournal {
    /// The roles the journal tools are published to, each with whose calls
    /// it reads. Roles are named exactly: an inherited role is listed itself.
    /// Empty, the journal records and no role reads it over MCP.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<JournalReader>,
    /// The session variable that names the person a call is made by.
    #[serde(default = "default_subject")]
    pub subject: String,
    /// Session variables kept beside each call, by name — what totals per
    /// team or per project group by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub record: Vec<String>,
    /// How many days a call is kept.
    #[serde(default = "default_retention_days")]
    pub retention_days: u32,
    /// The Postgres source whose database holds `donat.call_log`. Left out,
    /// it is the tenanted source when the deployment declares tenancy, and
    /// `default` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// One role that reads the journal.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JournalReader {
    pub role: String,
    pub rows: JournalRows,
    /// Why a `shared` reader reads calls that are not its own. Required on a
    /// `shared` reader where `permissions.yaml` sets `unbounded_permissions:
    /// declared`, and refused on an `own` one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unbounded: Option<UnboundedReason>,
}

/// Whose calls a reader reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalRows {
    /// The caller's own calls: those its person made, in its tenant.
    Own,
    /// Every call of the caller's tenant.
    Shared,
}

impl JournalRows {
    /// The word a declaration spells this with.
    pub fn as_str(self) -> &'static str {
        match self {
            JournalRows::Own => "own",
            JournalRows::Shared => "shared",
        }
    }
}

fn default_subject() -> String {
    DEFAULT_JOURNAL_SUBJECT.to_string()
}

fn default_retention_days() -> u32 {
    DEFAULT_RETENTION_DAYS
}

impl McpJournal {
    /// The reader entry of `role`, named exactly.
    pub fn reader(&self, role: &str) -> Option<&JournalReader> {
        self.permissions.iter().find(|reader| reader.role == role)
    }
}

/// Whether `name` is one of the engine's journal tools.
pub fn is_journal_tool_name(name: &str) -> bool {
    JOURNAL_TOOL_NAMES.contains(&name)
}

/// The source whose database holds the journal, or nothing when the
/// deployment keeps none: the one `journal.source` names, else the tenanted
/// source, else `default`. The tenanted source comes first among the defaults
/// because a call carries the tenant it was made in, and erasing a tenant is
/// one connection to one database.
pub fn journal_source(metadata: &Metadata) -> Option<&str> {
    let journal = metadata.mcp.journal.as_ref()?;
    Some(match (&journal.source, &metadata.tenancy) {
        (Some(source), _) => source,
        (None, Some(tenancy)) => &tenancy.source,
        (None, None) => DEFAULT_JOURNAL_SOURCE,
    })
}

/// What one `journal:` section can be refused for on its own.
pub(crate) fn validate_journal(mcp: &McpMetadata) -> Result<(), String> {
    let Some(journal) = &mcp.journal else {
        return Ok(());
    };
    if !(1..=MAX_RETENTION_DAYS).contains(&journal.retention_days) {
        return Err(format!(
            "journal.retention_days must be from 1 to {MAX_RETENTION_DAYS}"
        ));
    }
    let subject = &journal.subject;
    if !crate::knowledge::is_session_variable(subject) {
        return Err(format!(
            "journal.subject `{subject}` must be a session variable (X-Donat-…)"
        ));
    }
    if crate::knowledge::names_a_role(subject) {
        return Err(format!(
            "journal.subject `{subject}` says which role a request acts in, not who is asking"
        ));
    }
    if journal.record.len() > MAX_RECORDED_VARIABLES {
        return Err(format!(
            "journal.record may name at most {MAX_RECORDED_VARIABLES} session variables"
        ));
    }
    for (index, variable) in journal.record.iter().enumerate() {
        if !crate::knowledge::is_session_variable(variable) {
            return Err(format!(
                "journal.record `{variable}` must be a session variable (X-Donat-…)"
            ));
        }
        // The role is a column of every call already, and so is the person.
        if crate::knowledge::names_a_role(variable) {
            return Err(format!(
                "journal.record `{variable}` is kept already: every call records the role it was made in"
            ));
        }
        if crate::knowledge::same_session_variable(variable, subject) {
            return Err(format!(
                "journal.record `{variable}` is kept already: it is journal.subject, the person every call records"
            ));
        }
        if journal.record[..index]
            .iter()
            .any(|earlier| crate::knowledge::same_session_variable(earlier, variable))
        {
            return Err(format!("journal.record names `{variable}` twice"));
        }
    }
    for (index, reader) in journal.permissions.iter().enumerate() {
        if reader.role.is_empty() {
            return Err("journal.permissions: a role must be named".to_string());
        }
        if journal.permissions[..index]
            .iter()
            .any(|earlier| earlier.role == reader.role)
        {
            return Err(format!(
                "journal.permissions names role `{}` twice",
                reader.role
            ));
        }
        // A declaration the runtime ignores is a defect: an `own` reader is
        // bound to its caller, and a reason for not being bound would tell a
        // reviewer something false.
        if reader.rows == JournalRows::Own
            && let Some(reason) = reader.unbounded
        {
            return Err(format!(
                "journal.permissions role `{}` reads its own calls, so `unbounded: {}` says nothing true; remove it",
                reader.role,
                reason.as_str()
            ));
        }
    }
    Ok(())
}

/// What `journal:` names, checked against the composition that will serve
/// it: its roles, the variables against the tenant, the source, and the
/// reasons `unbounded_permissions: declared` asks for.
pub(crate) fn validate_journal_references(metadata: &Metadata) -> Result<(), String> {
    let Some(journal) = &metadata.mcp.journal else {
        return Ok(());
    };
    let declared = crate::roles::declared_roles(metadata);
    for reader in &journal.permissions {
        if !declared.contains(&reader.role) {
            return Err(format!(
                "journal.permissions role `{}` holds no permission anywhere in this deployment",
                reader.role
            ));
        }
        if reader.rows == JournalRows::Shared
            && reader.unbounded.is_none()
            && metadata.permissions.unbounded_permissions == UnboundedPolicy::Declared
        {
            return Err(format!(
                "journal.permissions role `{}` reads every call of its tenant (rows: shared), and permissions.yaml sets unbounded_permissions: declared: say why with `unbounded: operator` (or catalogue, worker, command)",
                reader.role
            ));
        }
    }
    if let Some(tenancy) = &metadata.tenancy {
        if crate::knowledge::same_session_variable(&tenancy.variable, &journal.subject) {
            return Err(format!(
                "journal.subject `{}` is the tenant of tenancy.yaml, not a person: every call in the tenant would be one person's",
                journal.subject
            ));
        }
        if let Some(variable) = journal
            .record
            .iter()
            .find(|variable| crate::knowledge::same_session_variable(&tenancy.variable, variable))
        {
            return Err(format!(
                "journal.record `{variable}` is kept already: every call records its tenant"
            ));
        }
    }
    let Some(name) = journal_source(metadata) else {
        return Ok(());
    };
    let Some(source) = metadata.sources.iter().find(|source| source.name == name) else {
        return Err(format!(
            "journal.source `{name}` is not a source of this deployment"
        ));
    };
    if source.kind != SourceKind::Postgres {
        return Err(format!(
            "journal.source `{name}` is not a Postgres source; the journal is kept in Postgres"
        ));
    }
    if let Some(tenancy) = &metadata.tenancy
        && tenancy.source != name
    {
        return Err(format!(
            "journal.source must be the tenanted source `{}`, so that erasing a tenant erases its journal",
            tenancy.source
        ));
    }
    Ok(())
}

/// Why a deployment may not track the table the journal is kept in, when one
/// of its sources does.
///
/// A tracked table is a resource: a select permission on it would read every
/// person's calls past the `own` and the tenant the tools apply, and an
/// insert or update permission would be a way to write a call nobody made.
/// The table is the engine's whether or not this deployment keeps a journal
/// yet.
pub(crate) fn tracked_journal_table(metadata: &Metadata) -> Option<String> {
    let source = metadata.sources.iter().find(|source| {
        source.tables.iter().any(|entry| {
            entry.table.schema() == JOURNAL_TABLE_SCHEMA && entry.table.name() == JOURNAL_TABLE_NAME
        })
    })?;
    Some(format!(
        "table `{JOURNAL_TABLE_SCHEMA}.{JOURNAL_TABLE_NAME}` is tracked in source `{}`; it holds the call journal, and only the engine reads or writes it: remove it from the source's tables",
        source.name
    ))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use crate::load_metadata_dir;

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    const DATABASES: &str = "\
- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: DONAT_DATABASE_URL
  tables:
    - table: { schema: public, name: item }
      select_permissions:
        - role: staff
          permission: { columns: '*', filter: {} }
        - role: manager
          permission: { columns: '*', filter: {} }
";

    const JOURNAL: &str = "\
journal:
  permissions:
    - { role: staff, rows: own }
    - { role: manager, rows: shared }
  record: [X-Donat-Team-Id]
  retention_days: 90
";

    fn deployment(files: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "donat_metadata_journal_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let base = [
            ("version.yaml", "version: 3\n"),
            ("databases/databases.yaml", DATABASES),
            ("mcp.yaml", JOURNAL),
        ];
        let mut written = std::collections::HashSet::new();
        for (rel, content) in files.iter().chain(base.iter()) {
            if !written.insert(*rel) {
                continue;
            }
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        root
    }

    /// The tail of what the deployment with `mcp` as its `mcp.yaml` (and
    /// `extra` beside it) is refused with.
    #[track_caller]
    fn refused(mcp: &str, extra: &[(&str, &str)]) -> String {
        let mut files = vec![("mcp.yaml", mcp)];
        files.extend_from_slice(extra);
        let root = deployment(&files);
        let message = load_metadata_dir(&root)
            .expect_err("the deployment must be refused")
            .to_string();
        message
            .split_once(": ")
            .map(|(_, rest)| rest.to_string())
            .unwrap_or(message)
    }

    #[test]
    fn the_journal_declaration_loads() {
        let metadata = load_metadata_dir(&deployment(&[])).expect("the deployment loads");
        let journal = metadata.mcp.journal.as_ref().expect("a journal");
        assert_eq!(journal.retention_days, 90);
        assert_eq!(journal.subject, "X-Donat-User-Id");
        assert_eq!(journal.record, ["X-Donat-Team-Id"]);
        assert_eq!(
            journal.reader("manager").map(|reader| reader.rows),
            Some(super::JournalRows::Shared)
        );
        assert_eq!(super::journal_source(&metadata), Some("default"));
    }

    #[test]
    fn an_empty_journal_keeps_thirty_days_and_names_no_reader() {
        let metadata =
            load_metadata_dir(&deployment(&[("mcp.yaml", "journal: {}\n")])).expect("loads");
        let journal = metadata.mcp.journal.expect("a journal");
        assert_eq!(journal.retention_days, 30);
        assert!(journal.permissions.is_empty());
        assert!(journal.record.is_empty());
    }

    #[test]
    fn a_misspelled_key_stops_the_load() {
        assert!(
            refused("journal:\n  retention: 30\n", &[]).contains("unknown field `retention`"),
            "a misspelling must not keep the journal for a default nobody chose"
        );
    }

    #[test]
    fn refusals_of_the_section_itself() {
        for (mcp, message) in [
            (
                "journal:\n  retention_days: 0\n",
                "journal.retention_days must be from 1 to 3650",
            ),
            (
                "journal:\n  retention_days: 3651\n",
                "journal.retention_days must be from 1 to 3650",
            ),
            (
                "journal:\n  subject: user\n",
                "journal.subject `user` must be a session variable (X-Donat-…)",
            ),
            (
                "journal:\n  subject: X-Donat-Role\n",
                "journal.subject `X-Donat-Role` says which role a request acts in, not who is asking",
            ),
            (
                "journal:\n  record: [team]\n",
                "journal.record `team` must be a session variable (X-Donat-…)",
            ),
            (
                "journal:\n  record: [X-Hasura-Role]\n",
                "journal.record `X-Hasura-Role` is kept already: every call records the role it was made in",
            ),
            (
                "journal:\n  record: [x-donat-user-id]\n",
                "journal.record `x-donat-user-id` is kept already: it is journal.subject, the person every call records",
            ),
            (
                "journal:\n  record: [X-Donat-Team-Id, X-Hasura-Team-Id]\n",
                "journal.record names `X-Hasura-Team-Id` twice",
            ),
            (
                "journal:\n  record: [X-Donat-A, X-Donat-B, X-Donat-C, X-Donat-D, X-Donat-E, X-Donat-F, X-Donat-G, X-Donat-H, X-Donat-I]\n",
                "journal.record may name at most 8 session variables",
            ),
            (
                "journal:\n  permissions:\n    - { role: staff, rows: own }\n    - { role: staff, rows: shared }\n",
                "journal.permissions names role `staff` twice",
            ),
            (
                "journal:\n  permissions:\n    - { role: staff, rows: own, unbounded: operator }\n",
                "journal.permissions role `staff` reads its own calls, so `unbounded: operator` says nothing true; remove it",
            ),
        ] {
            let refusal = refused(mcp, &[]);
            assert!(refusal.ends_with(message), "{mcp}\n{refusal}");
        }
    }

    #[test]
    fn refusals_against_the_composition() {
        let tenancy = "\
source: default
variable: X-Donat-Tenant-Id
key: tenant_id
registry:
  table: { schema: public, name: item }
  key: id
  status: { column: status, serving: [active] }
";
        for (mcp, extra, message) in [
            (
                "journal:\n  permissions:\n    - { role: auditor, rows: shared }\n",
                vec![],
                "journal.permissions role `auditor` holds no permission anywhere in this deployment",
            ),
            (
                "journal:\n  permissions:\n    - { role: manager, rows: shared }\n",
                vec![("permissions.yaml", "unbounded_permissions: declared\n")],
                "journal.permissions role `manager` reads every call of its tenant (rows: shared), and permissions.yaml sets unbounded_permissions: declared: say why with `unbounded: operator` (or catalogue, worker, command)",
            ),
            (
                "journal:\n  source: elsewhere\n",
                vec![],
                "journal.source `elsewhere` is not a source of this deployment",
            ),
            (
                "journal:\n  subject: X-Donat-Tenant-Id\n",
                vec![("tenancy.yaml", tenancy)],
                "journal.subject `X-Donat-Tenant-Id` is the tenant of tenancy.yaml, not a person: every call in the tenant would be one person's",
            ),
            (
                "journal:\n  record: [x-donat-tenant-id]\n",
                vec![("tenancy.yaml", tenancy)],
                "journal.record `x-donat-tenant-id` is kept already: every call records its tenant",
            ),
        ] {
            let refusal = refused(mcp, &extra);
            assert!(refusal.ends_with(message), "{mcp}\n{refusal}");
        }
    }

    #[test]
    fn a_shared_reader_with_a_reason_loads_where_reasons_are_declared() {
        let mcp = "journal:\n  permissions:\n    - { role: manager, rows: shared, unbounded: operator }\n";
        let databases = DATABASES.replace("filter: {} }", "filter: {}, unbounded: operator }");
        let root = deployment(&[
            ("mcp.yaml", mcp),
            ("databases/databases.yaml", &databases),
            ("permissions.yaml", "unbounded_permissions: declared\n"),
        ]);
        let metadata = load_metadata_dir(&root).expect("the deployment loads");
        assert_eq!(
            metadata.mcp.journal.expect("a journal").permissions[0].unbounded,
            Some(crate::UnboundedReason::Operator)
        );
    }

    #[test]
    fn a_tool_may_not_take_a_journal_tool_name() {
        for name in super::JOURNAL_TOOL_NAMES {
            let mcp = format!(
                "tools:\n  - name: {name}\n    description: A tool.\n    source: {{ action: nothing }}\n    permissions: [staff]\n"
            );
            let refusal = refused(&mcp, &[]);
            assert!(
                refusal.ends_with(&format!(
                    "tool name `{name}` is reserved for the engine's journal tools"
                )),
                "{refusal}"
            );
        }
    }

    #[test]
    fn tracking_the_journal_table_stops_the_load() {
        let databases = format!("{DATABASES}    - table: {{ schema: donat, name: call_log }}\n");
        let refusal = refused("journal: {}\n", &[("databases/databases.yaml", &databases)]);
        assert!(
            refusal.ends_with(
                "table `donat.call_log` is tracked in source `default`; it holds the call journal, and only the engine reads or writes it: remove it from the source's tables"
            ),
            "{refusal}"
        );
    }
}
