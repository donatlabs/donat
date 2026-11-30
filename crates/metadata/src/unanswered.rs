//! Unanswered questions: `context.unanswered` in `mcp.yaml` (ADR
//! api-surfaces/035).
//!
//! An agent that could not answer its person's question from what the
//! deployment gives it says so with one engine tool, `report_unanswered`: the
//! question, one of four reasons, and the tools it tried. The engine keeps the
//! report in `donat.unanswered_question`, an engine table its own migrations
//! create, for the role, person and tenant of the verified session — never for
//! anything the call names. The roles the block names as `readers` are given
//! two read-only tools, `list_unanswered` and `unanswered_totals`, over every
//! report of their own tenant, so that whoever owns the process can add the
//! missing knowledge, data or permission.
//!
//! What only the declaration can say is checked here when metadata loads; the
//! table's presence in the source is checked when the engine compiles its
//! state and by `donat validate`.

use serde::{Deserialize, Serialize};

use crate::bounds::{UnboundedPolicy, UnboundedReason};
use crate::types::{McpContext, Metadata, SourceKind};

/// The engine tool an agent reports a question it could not answer with.
pub const REPORT_UNANSWERED: &str = "report_unanswered";
/// The engine tool a reader lists the reported questions with.
pub const LIST_UNANSWERED: &str = "list_unanswered";
/// The engine tool a reader counts the reported questions with.
pub const UNANSWERED_TOTALS: &str = "unanswered_totals";

/// The engine's unanswered-question tools, in the order `tools/list` gives
/// them. Reserved whether or not this deployment declares the block yet.
pub const UNANSWERED_TOOL_NAMES: [&str; 3] =
    [REPORT_UNANSWERED, LIST_UNANSWERED, UNANSWERED_TOTALS];

/// Why an agent could not answer, in the words a report and a filter use.
///
/// - `no_knowledge`: nothing the deployment told it — no rule, example or
///   schema text — says how to answer.
/// - `no_data`: no tool published to it returns the data the answer needs.
/// - `not_permitted`: a tool exists, and the person's role was refused it or
///   its rows.
/// - `unclear`: the question could not be understood well enough to try.
pub const UNANSWERED_REASONS: [&str; 4] = ["no_knowledge", "no_data", "not_permitted", "unclear"];

/// The schema of the table reports are kept in.
pub const UNANSWERED_TABLE_SCHEMA: &str = "donat";
/// The table reports are kept in, created by the engine's own migrations.
pub const UNANSWERED_TABLE_NAME: &str = "unanswered_question";

/// How many days a report is kept when `retention_days` does not say.
pub const DEFAULT_RETENTION_DAYS: u32 = 90;
/// The most days a report may be kept: ten years.
pub const MAX_RETENTION_DAYS: u32 = 3_650;
/// The longest question a report keeps, in characters.
pub const MAX_QUESTION_CHARS: usize = 500;
/// The most tool names one report says it tried.
pub const MAX_TRIED: usize = 16;
/// The source that holds the reports when neither `source` nor tenancy names
/// one.
pub const DEFAULT_UNANSWERED_SOURCE: &str = "default";

/// `context.unanswered` in `mcp.yaml`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct McpUnanswered {
    /// The roles whose agents are given `report_unanswered`, named exactly:
    /// an inherited role is listed itself.
    #[serde(default)]
    pub roles: Vec<String>,
    /// The roles given `list_unanswered` and `unanswered_totals`, named
    /// exactly. Each reads every report of its own tenant. Empty, questions are
    /// kept and nobody reads them over MCP.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readers: Vec<String>,
    /// Why the readers read every person's questions. Required where
    /// `permissions.yaml` sets `unbounded_permissions: declared` and readers
    /// are named; refused where none are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unbounded: Option<UnboundedReason>,
    /// The session variable that names the person who asked.
    #[serde(default = "default_subject")]
    pub subject: String,
    /// How many days a report is kept.
    #[serde(default = "default_retention_days")]
    pub retention_days: u32,
    /// The Postgres source whose database holds `donat.unanswered_question`.
    /// Left out, it is the tenanted source when the deployment declares
    /// tenancy, and `default` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

fn default_subject() -> String {
    crate::knowledge::DEFAULT_STORE_SUBJECT.to_string()
}

fn default_retention_days() -> u32 {
    DEFAULT_RETENTION_DAYS
}

impl McpUnanswered {
    /// Whether `role`'s agent may report a question, named exactly.
    pub fn reports(&self, role: &str) -> bool {
        self.roles.iter().any(|named| named == role)
    }

    /// Whether `role` reads the reported questions, named exactly.
    pub fn reads(&self, role: &str) -> bool {
        self.readers.iter().any(|named| named == role)
    }
}

/// Whether `name` is one of the engine's unanswered-question tools.
pub fn is_unanswered_tool_name(name: &str) -> bool {
    UNANSWERED_TOOL_NAMES.contains(&name)
}

/// The declared block, when `mcp.yaml` has one.
pub fn declared(metadata: &Metadata) -> Option<&McpUnanswered> {
    metadata.mcp.context.as_ref()?.unanswered.as_ref()
}

/// The source whose database holds the reports, or nothing when the
/// deployment declares no block: the one `source` names, else the tenanted
/// source, else `default`. The tenanted source comes first among the defaults
/// because a report carries its tenant, and erasing a tenant is one
/// connection to one database.
pub fn unanswered_source(metadata: &Metadata) -> Option<&str> {
    let block = declared(metadata)?;
    Some(match (&block.source, &metadata.tenancy) {
        (Some(source), _) => source,
        (None, Some(tenancy)) => &tenancy.source,
        (None, None) => DEFAULT_UNANSWERED_SOURCE,
    })
}

/// What one `context.unanswered` block can be refused for on its own.
pub(crate) fn validate_unanswered(context: &McpContext) -> Result<(), String> {
    let Some(block) = &context.unanswered else {
        return Ok(());
    };
    if block.roles.is_empty() {
        return Err(
            "context.unanswered must name at least one role in `roles`: the roles whose agents report a question they could not answer"
                .to_string(),
        );
    }
    if !(1..=MAX_RETENTION_DAYS).contains(&block.retention_days) {
        return Err(format!(
            "context.unanswered.retention_days must be from 1 to {MAX_RETENTION_DAYS}"
        ));
    }
    let subject = &block.subject;
    if !crate::knowledge::is_session_variable(subject) {
        return Err(format!(
            "context.unanswered.subject `{subject}` must be a session variable (X-Donat-…)"
        ));
    }
    if crate::knowledge::names_a_role(subject) {
        return Err(format!(
            "context.unanswered.subject `{subject}` says which role a request acts in, not who is asking"
        ));
    }
    for (list, roles) in [("roles", &block.roles), ("readers", &block.readers)] {
        for (index, role) in roles.iter().enumerate() {
            if role.is_empty() {
                return Err(format!("context.unanswered.{list}: a role must be named"));
            }
            if roles[..index].contains(role) {
                return Err(format!(
                    "context.unanswered.{list} names role `{role}` twice"
                ));
            }
        }
    }
    // A declaration the runtime ignores is a defect: with nobody reading, a
    // reason for reading unbounded would tell a reviewer something false.
    if block.readers.is_empty()
        && let Some(reason) = block.unbounded
    {
        return Err(format!(
            "context.unanswered names no readers, so `unbounded: {}` says nothing true; remove it",
            reason.as_str()
        ));
    }
    Ok(())
}

/// What `context.unanswered` names, checked against the composition that will
/// serve it: its roles, the person against the tenant, the source, and the
/// reason `unbounded_permissions: declared` asks for.
pub(crate) fn validate_unanswered_references(metadata: &Metadata) -> Result<(), String> {
    let Some(block) = declared(metadata) else {
        return Ok(());
    };
    let known = crate::roles::declared_roles(metadata);
    for (list, roles) in [("roles", &block.roles), ("readers", &block.readers)] {
        if let Some(role) = roles.iter().find(|role| !known.contains(*role)) {
            return Err(format!(
                "context.unanswered.{list} names role `{role}`, which holds no permission anywhere in this deployment"
            ));
        }
    }
    if !block.readers.is_empty()
        && block.unbounded.is_none()
        && metadata.permissions.unbounded_permissions == UnboundedPolicy::Declared
    {
        return Err(
            "context.unanswered.readers read every question asked in their tenant, and permissions.yaml sets unbounded_permissions: declared: say why with `unbounded: operator` (or catalogue, worker, command)"
                .to_string(),
        );
    }
    if let Some(tenancy) = &metadata.tenancy
        && crate::knowledge::same_session_variable(&tenancy.variable, &block.subject)
    {
        return Err(format!(
            "context.unanswered.subject `{}` is the tenant of tenancy.yaml, not a person: every question in the tenant would be one person's",
            block.subject
        ));
    }
    let Some(name) = unanswered_source(metadata) else {
        return Ok(());
    };
    let Some(source) = metadata.sources.iter().find(|source| source.name == name) else {
        return Err(format!(
            "context.unanswered.source `{name}` is not a source of this deployment"
        ));
    };
    if source.kind != SourceKind::Postgres {
        return Err(format!(
            "context.unanswered.source `{name}` is not a Postgres source; unanswered questions are kept in Postgres"
        ));
    }
    if let Some(tenancy) = &metadata.tenancy
        && tenancy.source != name
    {
        return Err(format!(
            "context.unanswered.source must be the tenanted source `{}`, so that erasing a tenant erases its questions",
            tenancy.source
        ));
    }
    Ok(())
}

/// Why a deployment may not track the table reports are kept in, when one of
/// its sources does: a select permission would read every person's questions
/// past the tenant, and an insert permission would write a question nobody
/// asked. The table is the engine's whether or not this deployment declares
/// the block yet.
pub(crate) fn tracked_unanswered_table(metadata: &Metadata) -> Option<String> {
    let source = metadata.sources.iter().find(|source| {
        source.tables.iter().any(|entry| {
            entry.table.schema() == UNANSWERED_TABLE_SCHEMA
                && entry.table.name() == UNANSWERED_TABLE_NAME
        })
    })?;
    Some(format!(
        "table `{UNANSWERED_TABLE_SCHEMA}.{UNANSWERED_TABLE_NAME}` is tracked in source `{}`; it holds the questions agents could not answer, and only the engine reads or writes it: remove it from the source's tables",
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

    const MCP: &str = "\
context:
  permissions: [staff]
  unanswered:
    roles: [staff]
    readers: [manager]
    retention_days: 30
";

    fn deployment(files: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "donat_metadata_unanswered_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let base = [
            ("version.yaml", "version: 3\n"),
            ("databases/databases.yaml", DATABASES),
            ("mcp.yaml", MCP),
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
        let message = load_metadata_dir(&deployment(&files))
            .expect_err("the deployment must be refused")
            .to_string();
        message
            .split_once(": ")
            .map(|(_, rest)| rest.to_string())
            .unwrap_or(message)
    }

    fn with(block: &str) -> String {
        format!("context:\n  permissions: [staff]\n  unanswered:\n{block}")
    }

    #[test]
    fn the_declaration_loads() {
        let metadata = load_metadata_dir(&deployment(&[])).expect("the deployment loads");
        let block = super::declared(&metadata).expect("a block");
        assert_eq!(block.roles, ["staff"]);
        assert_eq!(block.readers, ["manager"]);
        assert_eq!(block.retention_days, 30);
        assert_eq!(block.subject, "X-Donat-User-Id");
        assert!(block.reports("staff") && !block.reports("manager"));
        assert!(block.reads("manager") && !block.reads("staff"));
        assert_eq!(super::unanswered_source(&metadata), Some("default"));
    }

    #[test]
    fn retention_defaults_to_ninety_days_and_stays_within_ten_years() {
        let metadata =
            load_metadata_dir(&deployment(&[("mcp.yaml", &with("    roles: [staff]\n"))]))
                .expect("the deployment loads");
        assert_eq!(super::declared(&metadata).unwrap().retention_days, 90);
        for days in ["0", "3651"] {
            assert_eq!(
                refused(
                    &with(&format!("    roles: [staff]\n    retention_days: {days}\n")),
                    &[]
                ),
                "context.unanswered.retention_days must be from 1 to 3650"
            );
        }
        load_metadata_dir(&deployment(&[(
            "mcp.yaml",
            &with("    roles: [staff]\n    retention_days: 3650\n"),
        )]))
        .expect("ten years is allowed");
    }

    #[test]
    fn roles_and_readers_must_be_declared_roles() {
        assert_eq!(
            refused(&with("    roles: [stafff]\n"), &[]),
            "context.unanswered.roles names role `stafff`, which holds no permission anywhere in this deployment"
        );
        assert_eq!(
            refused(&with("    roles: [staff]\n    readers: [boss]\n"), &[]),
            "context.unanswered.readers names role `boss`, which holds no permission anywhere in this deployment"
        );
        assert_eq!(
            refused(&with("    roles: []\n"), &[]),
            "context.unanswered must name at least one role in `roles`: the roles whose agents report a question they could not answer"
        );
        assert_eq!(
            refused(&with("    roles: [staff, staff]\n"), &[]),
            "context.unanswered.roles names role `staff` twice"
        );
    }

    #[test]
    fn the_subject_is_a_person() {
        assert_eq!(
            refused(&with("    roles: [staff]\n    subject: user_id\n"), &[]),
            "context.unanswered.subject `user_id` must be a session variable (X-Donat-…)"
        );
        assert_eq!(
            refused(
                &with("    roles: [staff]\n    subject: X-Donat-Role\n"),
                &[]
            ),
            "context.unanswered.subject `X-Donat-Role` says which role a request acts in, not who is asking"
        );
    }

    #[test]
    fn unbounded_is_asked_for_where_declared_and_refused_without_readers() {
        let declared = [("permissions.yaml", "unbounded_permissions: declared\n")];
        // The table permissions above are unbounded too; give them reasons so
        // only the block is in question.
        let databases = DATABASES.replace("filter: {} }", "filter: {}, unbounded: operator }");
        let files = [
            declared[0],
            ("databases/databases.yaml", databases.as_str()),
        ];
        assert_eq!(
            refused(MCP, &files),
            "context.unanswered.readers read every question asked in their tenant, and permissions.yaml sets unbounded_permissions: declared: say why with `unbounded: operator` (or catalogue, worker, command)"
        );
        let mut accepted = vec![(
            "mcp.yaml",
            "context:\n  permissions: [staff]\n  unanswered:\n    roles: [staff]\n    readers: [manager]\n    unbounded: operator\n",
        )];
        accepted.extend_from_slice(&files);
        load_metadata_dir(&deployment(&accepted)).expect("a reason is given");
        assert_eq!(
            refused(&with("    roles: [staff]\n    unbounded: operator\n"), &[]),
            "context.unanswered names no readers, so `unbounded: operator` says nothing true; remove it"
        );
    }

    #[test]
    fn the_tools_are_reserved_and_the_table_is_never_tracked() {
        let mcp = "\
tools:
  - name: list_unanswered
    description: x
    source: { action: whatever }
    permissions: [staff]
";
        assert_eq!(
            refused(mcp, &[]),
            "tool name `list_unanswered` is reserved for the engine's unanswered-question tools"
        );
        let databases =
            format!("{DATABASES}    - table: {{ schema: donat, name: unanswered_question }}\n");
        let message = load_metadata_dir(&deployment(&[(
            "databases/databases.yaml",
            databases.as_str(),
        )]))
        .expect_err("tracking the table is refused")
        .to_string();
        assert!(
            message.contains("table `donat.unanswered_question` is tracked in source `default`"),
            "{message}"
        );
    }

    #[test]
    fn the_source_is_a_postgres_source_of_the_deployment() {
        assert_eq!(
            refused(&with("    roles: [staff]\n    source: elsewhere\n"), &[]),
            "context.unanswered.source `elsewhere` is not a source of this deployment"
        );
    }
}
