//! Supervision of a published tool: the `approval:` block on a tool of
//! `mcp.yaml`, the `preview:` section that publishes `preview_call`, and the
//! optional `approvals:` section that says who a person is.
//!
//! A call of a tool that declares `approval:` is not made when it needs a
//! person's decision: the engine keeps it in `donat.approval_request`, an
//! engine table, and an approver role `by` admits decides it. `preview:`
//! publishes the one engine tool that runs a published write and rolls it
//! back. Neither grants a permission: approval supervises one published tool
//! on the MCP surface, and the call still runs under the permissions of the
//! person who asked.
//!
//! What only the declaration can say is checked here, when metadata loads:
//! the names the engine serves its supervision tools under, an approver list
//! that names somebody, a block on a tool that can be supervised at all, and
//! the engine table left untracked. What needs the catalog or the rule
//! catalog — the condition's rule and bindings, the source a call is kept in,
//! whether an approver could make the call — is checked when the engine
//! compiles its state and by `donat validate`.

use crate::types::{McpApproval, McpMetadata, McpTableOperationKind, Metadata};

/// The engine tool that runs a published write and rolls it back.
pub const PREVIEW_CALL: &str = "preview_call";
/// The engine tool a requester lists their own waiting calls with.
pub const LIST_MY_CALLS: &str = "list_my_calls";
/// The engine tool an approver lists what waits for them with.
pub const LIST_PENDING_CALLS: &str = "list_pending_calls";
/// The engine tool an approver approves, and so makes, a waiting call with.
pub const APPROVE_CALL: &str = "approve_call";
/// The engine tool an approver rejects a waiting call with.
pub const REJECT_CALL: &str = "reject_call";

/// The engine's supervision tools, in the order `tools/list` gives them.
/// Reserved whether or not this deployment supervises anything yet.
pub const SUPERVISION_TOOL_NAMES: [&str; 5] = [
    PREVIEW_CALL,
    LIST_MY_CALLS,
    LIST_PENDING_CALLS,
    APPROVE_CALL,
    REJECT_CALL,
];

/// The schema of the table calls waiting for approval are kept in.
pub const APPROVAL_TABLE_SCHEMA: &str = "donat";
/// The table calls waiting for approval are kept in, created by the engine's
/// own migrations.
pub const APPROVAL_TABLE_NAME: &str = "approval_request";

/// The session variable that names a person when `approvals.subject` does not
/// say otherwise: the one `context.store_query` defaults to.
pub const DEFAULT_APPROVALS_SUBJECT: &str = crate::knowledge::DEFAULT_STORE_SUBJECT;

/// Whether `name` is one of the engine's supervision tools.
pub fn is_supervision_tool_name(name: &str) -> bool {
    SUPERVISION_TOOL_NAMES.contains(&name)
}

/// Every published tool that declares `approval:`, as `(name, permissions,
/// approval)`: saved tools first, then table tool operations, in file order.
pub fn supervised_tools(
    mcp: &McpMetadata,
) -> impl Iterator<Item = (&str, &[String], &McpApproval)> {
    let saved = mcp.tools.iter().filter_map(|tool| {
        tool.approval
            .as_ref()
            .map(|approval| (tool.name.as_str(), tool.permissions.as_slice(), approval))
    });
    let table = mcp
        .table_tools
        .iter()
        .flat_map(|entry| &entry.operations)
        .filter_map(|operation| {
            operation.approval.as_ref().map(|approval| {
                (
                    operation.name.as_str(),
                    operation.permissions.as_slice(),
                    approval,
                )
            })
        });
    let upstream = mcp
        .upstreams
        .iter()
        .flat_map(|upstream| &upstream.tools)
        .filter_map(|tool| {
            tool.approval
                .as_ref()
                .map(|approval| (tool.name.as_str(), tool.permissions.as_slice(), approval))
        });
    saved.chain(table).chain(upstream)
}

/// `approvals:` names how requests are kept, so it needs a tool that
/// declares `approval:` — judged over the composition, since the section and
/// the tools may come from different directories of one (`extends`). A
/// declaration the runtime would ignore is a defect.
pub(crate) fn approvals_used(mcp: &McpMetadata) -> Result<(), String> {
    if mcp.approvals.is_some() && supervised_tools(mcp).next().is_none() {
        return Err(
            "approvals: says how requests for approval are kept, but no tool declares approval:"
                .to_string(),
        );
    }
    Ok(())
}

/// What one `mcp.yaml` says about supervision that it can be refused for on
/// its own: an approver list that names nobody, a block on an action or a
/// condition on a table tool, an empty `preview:`, and a subject that is not
/// a person. An `approvals:` section nothing uses is [`approvals_used`]'s.
pub(crate) fn validate_supervision(mcp: &McpMetadata) -> Result<(), String> {
    for tool in &mcp.tools {
        let Some(approval) = &tool.approval else {
            continue;
        };
        if approval.by.is_empty() {
            return Err(format!(
                "tool `{}`: approval.by must name at least one role",
                tool.name
            ));
        }
        // An action's handler is outside the database: a call of it cannot be
        // held, approved, and then run exactly once in one transaction.
        if let Some(action) = &tool.source.action {
            return Err(format!(
                "tool `{}` runs action `{action}`: an action calls a handler outside the database, so a call of it cannot be approved and then run exactly once; publish the command that starts the work instead",
                tool.name
            ));
        }
    }
    for operation in mcp.table_tools.iter().flat_map(|entry| &entry.operations) {
        let Some(approval) = &operation.approval else {
            continue;
        };
        if approval.by.is_empty() {
            return Err(format!(
                "tool `{}`: approval.by must name at least one role",
                operation.name
            ));
        }
        if approval.when.is_some() {
            return Err(format!(
                "table tool `{}`: approval.when reads arguments by name, and a table tool's arguments are a filter and a set; publish a saved mutation whose variables carry the values the condition reads",
                operation.name
            ));
        }
    }
    for upstream in &mcp.upstreams {
        // One upstream tool published twice, once waiting and once not, is a
        // way round the approval.
        for tool in upstream.tools.iter().filter(|tool| tool.approval.is_some()) {
            if let Some(other) = upstream.tools.iter().find(|other| {
                other.upstream == tool.upstream
                    && other.name != tool.name
                    && other.approval.is_none()
            }) {
                return Err(format!(
                    "upstream tool `{}` waits for approval, and `{}` publishes the same `{}` without it: a call could go round the approval",
                    tool.name, other.name, tool.upstream
                ));
            }
            // An upstream called with an OAuth2 account may wait as well: an
            // approved call is the requester's, sent with the account of the
            // person who asked (`holder: person`), found from the session the
            // request was kept with, or with the deployment's own (`holder:
            // deployment`) — never with the approver's (ADR api-surfaces/034).
        }
    }
    for tool in mcp.upstreams.iter().flat_map(|upstream| &upstream.tools) {
        let Some(approval) = &tool.approval else {
            continue;
        };
        if approval.by.is_empty() {
            return Err(format!(
                "tool `{}`: approval.by must name at least one role",
                tool.name
            ));
        }
        if approval.when.is_some() {
            return Err(format!(
                "upstream tool `{}`: approval.when is judged over a saved query's typed variables, and an upstream tool has none; leave `when` out and every call waits",
                tool.name
            ));
        }
    }
    if let Some(preview) = &mcp.preview
        && preview.permissions.is_empty()
    {
        return Err("preview.permissions must name at least one role".to_string());
    }
    if let Some(approvals) = &mcp.approvals {
        let subject = &approvals.subject;
        if !crate::knowledge::is_session_variable(subject) {
            return Err(format!(
                "approvals.subject `{subject}` must be a session variable (X-Donat-…)"
            ));
        }
        if crate::knowledge::names_a_role(subject) {
            return Err(format!(
                "approvals.subject `{subject}` says which role a request acts in, not who is asking"
            ));
        }
    }
    Ok(())
}

/// What `approval:` and `preview:` name, checked against the composition that
/// will serve them: the roles they list, and whether the tool changes data.
pub(crate) fn validate_supervision_references(metadata: &Metadata) -> Result<(), String> {
    let declared = crate::roles::declared_roles(metadata);
    let inherited = &metadata.inherited_roles;
    for (name, permissions, approval) in supervised_tools(&metadata.mcp) {
        if tool_reads_only(metadata, name) {
            return Err(format!(
                "tool `{name}` only reads; approval is for a tool that changes data"
            ));
        }
        if let Some(role) = approval.by.iter().find(|role| !declared.contains(*role)) {
            return Err(format!(
                "tool `{name}`: approval.by role `{role}` holds no permission anywhere in this deployment"
            ));
        }
        // The person who asks never decides at the desk they asked at, so a
        // role whose only approver is itself would wait for ever.
        let approvers: Vec<&String> = declared
            .iter()
            .filter(|role| crate::roles::role_admitted(&approval.by, inherited, role))
            .collect();
        for requester in declared
            .iter()
            .filter(|role| crate::roles::role_admitted(permissions, inherited, role))
        {
            if approvers.iter().all(|approver| *approver == requester) {
                return Err(format!(
                    "tool `{name}`: a call by role `{requester}` could never be approved: approval.by admits no role but `{requester}`"
                ));
            }
        }
    }
    if let Some(preview) = &metadata.mcp.preview
        && let Some(role) = preview
            .permissions
            .iter()
            .find(|role| !declared.contains(*role))
    {
        return Err(format!(
            "preview role `{role}` holds no permission anywhere in this deployment"
        ));
    }
    if let (Some(approvals), Some(tenancy)) = (&metadata.mcp.approvals, &metadata.tenancy)
        && crate::knowledge::same_session_variable(&tenancy.variable, &approvals.subject)
    {
        return Err(format!(
            "approvals.subject `{}` is the tenant of tenancy.yaml, not a person",
            approvals.subject
        ));
    }
    Ok(())
}

/// Whether the published tool `name` only reads: a table tool's `query`, or a
/// saved tool whose document holds only queries ([`saved_query_reads_only`]).
fn tool_reads_only(metadata: &Metadata, name: &str) -> bool {
    // An upstream tool reads only when the analyst vouched so.
    if let Some(tool) = metadata
        .mcp
        .upstreams
        .iter()
        .flat_map(|upstream| &upstream.tools)
        .find(|tool| tool.name == name)
    {
        return tool.reads_only;
    }
    if let Some(tool) = metadata.mcp.tools.iter().find(|tool| tool.name == name) {
        return tool
            .source
            .saved_query
            .as_ref()
            .and_then(|source| {
                metadata
                    .query_collections
                    .iter()
                    .find(|collection| collection.name == source.collection)
                    .and_then(|collection| {
                        collection
                            .definition
                            .queries
                            .iter()
                            .find(|query| query.name == source.query)
                    })
            })
            .is_some_and(|query| saved_query_reads_only(&query.query));
    }
    metadata
        .mcp
        .table_tools
        .iter()
        .flat_map(|entry| &entry.operations)
        .find(|operation| operation.name == name)
        .is_some_and(|operation| matches!(operation.operation, McpTableOperationKind::Query))
}

/// Whether a saved GraphQL document only reads: it parses, holds at least one
/// operation, and every operation is a query. A mutation, a subscription or a
/// document that does not parse does not.
///
/// This is the one answer to "does this saved tool only read": the
/// annotation `tools/list` gives an agent, the rule `store_query` applies and
/// the refusal of `approval:` on a reading tool all ask it.
pub fn saved_query_reads_only(query: &str) -> bool {
    use graphql_parser::query::{Definition, OperationDefinition};

    let Ok(document) = graphql_parser::parse_query::<String>(query) else {
        return false;
    };
    let mut found_operation = false;
    for definition in document.definitions {
        let Definition::Operation(operation) = definition else {
            continue;
        };
        found_operation = true;
        if !matches!(
            operation,
            OperationDefinition::SelectionSet(_) | OperationDefinition::Query(_)
        ) {
            return false;
        }
    }
    found_operation
}

/// Why a deployment may not track the table calls waiting for approval are
/// kept in, when one of its sources does.
///
/// A tracked table is a resource: a select permission on it would hand one
/// person's waiting calls and captured session to another, and an insert or
/// update permission would be a way to write whose a call is, or its
/// decision, that no tool checks. The table is the engine's whether or not
/// this deployment supervises anything yet.
pub(crate) fn tracked_approval_table(metadata: &Metadata) -> Option<String> {
    let source = metadata.sources.iter().find(|source| {
        source.tables.iter().any(|entry| {
            entry.table.schema() == APPROVAL_TABLE_SCHEMA
                && entry.table.name() == APPROVAL_TABLE_NAME
        })
    })?;
    Some(format!(
        "table `{APPROVAL_TABLE_SCHEMA}.{APPROVAL_TABLE_NAME}` is tracked in source `{}`; it holds calls waiting for approval, and only the engine reads or writes it: remove it from the source's tables",
        source.name
    ))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    use crate::{LoadError, load_metadata_dir};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// `clerk` reads and changes pets, `manager` reads and changes them,
    /// `auditor` only reads.
    const DATABASES: &str = "\
- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: DONAT_DATABASE_URL
  tables:
    - table: { schema: public, name: pet }
      select_permissions:
        - role: clerk
          permission: { columns: '*', filter: {} }
        - role: manager
          permission: { columns: '*', filter: {} }
        - role: auditor
          permission: { columns: '*', filter: {} }
      insert_permissions:
        - role: clerk
          permission: { columns: '*', check: {} }
      update_permissions:
        - role: clerk
          permission: { columns: '*', filter: {}, check: {} }
        - role: manager
          permission: { columns: '*', filter: {}, check: {} }
";

    const QUERY_COLLECTIONS: &str = "\
- name: agent
  definition:
    queries:
      - name: SellPet
        query: |
          mutation ($id: Int!, $price: numeric!) {
            update_pet_by_pk(pk_columns: {id: $id}, _set: {status: \"sold\", price: $price}) { id status }
          }
      - name: Pets
        query: |
          query { pet { id name } }
";

    const ACTIONS: &str = "\
actions:
  - name: notify_vendor
    definition:
      kind: synchronous
      type: mutation
      arguments:
        - { name: pet_id, type: Int! }
      output_type: Notified
      handler: http://127.0.0.1:1/notify
    permissions:
      - role: clerk
custom_types:
  objects:
    - name: Notified
      fields:
        - { name: ok, type: Boolean! }
";

    const RULES: &str = "\
rules:
  - name: sale_needs_a_manager
    description: the pet is sold at 400 dollars or more
    parameters: { price: decimal! }
    result: bool!
    expression: \"price >= 400.00\"
";

    /// Every kind of tool, two of them supervised, and `preview:`.
    const MCP: &str = "\
tools:
  - name: sell_pet_tool
    description: Sell one pet.
    source: { saved_query: { collection: agent, query: SellPet } }
    permissions: [clerk]
    approval:
      by: [manager]
      when:
        rule: sale_needs_a_manager
        with:
          price: { arg: price }
  - name: pets_search
    description: List the pets.
    source: { saved_query: { collection: agent, query: Pets } }
    permissions: [clerk, auditor]
  - name: notify_vendor_tool
    description: Tell the vendor.
    source: { action: notify_vendor }
    permissions: [clerk]
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - operation: update
        name: pets_update
        description: Change pets.
        permissions: [clerk]
        approval:
          by: [manager]
      - { operation: insert, name: pets_insert, description: Add a pet., permissions: [clerk] }
      - { operation: query, name: pets_lookup, description: Search pets., permissions: [clerk, auditor] }
preview:
  permissions: [clerk]
";

    /// The deployment above with `files` written over it.
    fn deployment(files: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "donat_metadata_supervision_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let base = [
            ("version.yaml", "version: 3\n"),
            ("databases/databases.yaml", DATABASES),
            ("query_collections.yaml", QUERY_COLLECTIONS),
            ("actions.yaml", ACTIONS),
            ("rules.yaml", RULES),
            ("mcp.yaml", MCP),
        ];
        for (rel, content) in base.iter().chain(files) {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        root
    }

    fn mcp_refusal(root: &Path, message: &str) -> String {
        format!(
            "invalid MCP metadata in {}: {message}",
            root.join("mcp.yaml").display()
        )
    }

    /// What the deployment with `mcp` as its `mcp.yaml` is refused with.
    #[track_caller]
    fn refused(mcp: &str, extra: &[(&str, &str)]) -> (PathBuf, String) {
        let mut files = vec![("mcp.yaml", mcp)];
        files.extend_from_slice(extra);
        let root = deployment(&files);
        let message = load_metadata_dir(&root)
            .expect_err("the deployment must be refused")
            .to_string();
        (root, message)
    }

    /// The `mcp.yaml` refusal of the deployment with `mcp` as its `mcp.yaml`.
    #[track_caller]
    fn assert_mcp_refused(mcp: &str, extra: &[(&str, &str)], message: &str) {
        let (root, refusal) = refused(mcp, extra);
        assert_eq!(refusal, mcp_refusal(&root, message));
    }

    #[test]
    fn the_supervision_declaration_loads() {
        let root = deployment(&[]);
        let metadata = load_metadata_dir(&root).expect("the deployment loads");
        let tool = &metadata.mcp.tools[0];
        let approval = tool.approval.as_ref().expect("sell_pet_tool is supervised");
        assert_eq!(approval.by, ["manager"]);
        let when = approval.when.as_ref().expect("with a condition");
        assert_eq!(when.rule, "sale_needs_a_manager");
        assert_eq!(when.with["price"].arg, "price");
        let operation = &metadata.mcp.table_tools[0].operations[0];
        let approval = operation
            .approval
            .as_ref()
            .expect("pets_update is supervised");
        assert!(approval.when.is_none());
        assert_eq!(
            metadata.mcp.preview.as_ref().expect("preview").permissions,
            ["clerk"]
        );
        assert!(metadata.mcp.approvals.is_none());
        // A supervised deployment is not an empty publication.
        assert!(!metadata.mcp.is_empty());

        // `approvals:` says who a person is, X-Donat-User-Id when it does not.
        let root = deployment(&[(
            "mcp.yaml",
            &format!("{MCP}approvals:\n  subject: X-Donat-Employee\n"),
        )]);
        let metadata = load_metadata_dir(&root).expect("the deployment loads");
        assert_eq!(
            metadata.mcp.approvals.expect("approvals").subject,
            "X-Donat-Employee"
        );
        let root = deployment(&[("mcp.yaml", &format!("{MCP}approvals: {{}}\n"))]);
        let metadata = load_metadata_dir(&root).expect("the deployment loads");
        assert_eq!(
            metadata.mcp.approvals.expect("approvals").subject,
            "X-Donat-User-Id"
        );
    }

    #[test]
    fn l1_a_published_tool_may_not_take_a_supervision_tools_name() {
        let without_sections = MCP.replace("preview:\n  permissions: [clerk]\n", "");
        for name in super::SUPERVISION_TOOL_NAMES {
            for mcp in [MCP, without_sections.as_str()] {
                // The names are the engine's whether or not this deployment
                // supervises anything yet.
                for published in ["sell_pet_tool", "pets_lookup"] {
                    assert_mcp_refused(
                        &mcp.replace(&format!("name: {published}"), &format!("name: {name}")),
                        &[],
                        &format!(
                            "tool name `{name}` is reserved for the engine's supervision tools"
                        ),
                    );
                }
            }
        }
        assert_eq!(
            super::SUPERVISION_TOOL_NAMES,
            [
                "preview_call",
                "list_my_calls",
                "list_pending_calls",
                "approve_call",
                "reject_call"
            ]
        );
    }

    #[test]
    fn l2_a_misspelled_key_in_a_tool_stops_the_load() {
        // Without the refusal each of these would publish a write nobody
        // supervises.
        for (from, to, field) in [
            (
                "    approval:\n      by: [manager]\n      when:",
                "    aproval:\n      by: [manager]\n      when:",
                "aproval",
            ),
            (
                "        approval:\n          by: [manager]\n",
                "        approvals:\n          by: [manager]\n",
                "approvals",
            ),
            (
                "      by: [manager]\n      when:",
                "      bye: [manager]\n      when:",
                "bye",
            ),
            (
                "        rule: sale_needs_a_manager\n",
                "        rule: sale_needs_a_manager\n        unless: true\n",
                "unless",
            ),
            (
                "          price: { arg: price }\n",
                "          price: { argument: price }\n",
                "argument",
            ),
            (
                "preview:\n  permissions: [clerk]\n",
                "preview:\n  permisions: [clerk]\n",
                "permisions",
            ),
            (
                "  - table: { schema: public, name: pet }\n",
                "  - table: { schema: public, name: pet }\n    approval: { by: [manager] }\n",
                "approval",
            ),
        ] {
            assert!(MCP.contains(from), "{from}");
            let (_, refusal) = refused(&MCP.replace(from, to), &[]);
            assert!(
                refusal.contains(&format!("unknown field `{field}`")),
                "{field}: {refusal}"
            );
        }
        let (_, refusal) = refused(
            &format!("{MCP}approvals:\n  subjet: X-Donat-User-Id\n"),
            &[],
        );
        assert!(refusal.contains("unknown field `subjet`"), "{refusal}");
    }

    #[test]
    fn l3_an_approver_list_names_somebody() {
        assert_mcp_refused(
            &MCP.replace(
                "    approval:\n      by: [manager]\n",
                "    approval:\n      by: []\n",
            ),
            &[],
            "tool `sell_pet_tool`: approval.by must name at least one role",
        );
        assert_mcp_refused(
            &MCP.replace(
                "        approval:\n          by: [manager]\n",
                "        approval: {}\n",
            ),
            &[],
            "tool `pets_update`: approval.by must name at least one role",
        );
    }

    #[test]
    fn l4_an_approver_role_holds_a_permission() {
        assert_mcp_refused(
            &MCP.replace(
                "    approval:\n      by: [manager]\n",
                "    approval:\n      by: [manger]\n",
            ),
            &[],
            "tool `sell_pet_tool`: approval.by role `manger` holds no permission anywhere in this deployment",
        );
        assert_mcp_refused(
            &MCP.replace(
                "          by: [manager]\n",
                "          by: [manager, boss]\n",
            ),
            &[],
            "tool `pets_update`: approval.by role `boss` holds no permission anywhere in this deployment",
        );
    }

    #[test]
    fn l5_every_requester_has_an_approver_other_than_itself() {
        assert_mcp_refused(
            &MCP.replace(
                "    permissions: [clerk]\n    approval:\n      by: [manager]\n",
                "    permissions: [clerk, manager]\n    approval:\n      by: [manager]\n",
            ),
            &[],
            "tool `sell_pet_tool`: a call by role `manager` could never be approved: approval.by admits no role but `manager`",
        );
        // An inherited role composed of the approver is that approver.
        assert_mcp_refused(
            &MCP.replace(
                "        permissions: [clerk]\n        approval:\n          by: [manager]\n",
                "        permissions: [clerk]\n        approval:\n          by: [senior]\n",
            ),
            &[(
                "inherited_roles.yaml",
                "- role_name: senior\n  role_set: [clerk]\n",
            )],
            "tool `pets_update`: a call by role `senior` could never be approved: approval.by admits no role but `senior`",
        );
        // Two approvers: each requester has the other.
        let root = deployment(&[(
            "mcp.yaml",
            &MCP.replace(
                "    permissions: [clerk]\n    approval:\n      by: [manager]\n",
                "    permissions: [clerk, manager]\n    approval:\n      by: [manager, clerk]\n",
            ),
        )]);
        assert!(load_metadata_dir(&root).is_ok());
    }

    #[test]
    fn l6_a_tool_that_only_reads_is_not_supervised() {
        assert_mcp_refused(
            &MCP.replace(
                "    permissions: [clerk, auditor]\n  - name: notify_vendor_tool",
                "    permissions: [clerk, auditor]\n    approval: { by: [manager] }\n  - name: notify_vendor_tool",
            ),
            &[],
            "tool `pets_search` only reads; approval is for a tool that changes data",
        );
        assert_mcp_refused(
            &MCP.replace(
                "{ operation: query, name: pets_lookup, description: Search pets., permissions: [clerk, auditor] }",
                "{ operation: query, name: pets_lookup, description: Search pets., permissions: [clerk, auditor], approval: { by: [manager] } }",
            ),
            &[],
            "tool `pets_lookup` only reads; approval is for a tool that changes data",
        );
    }

    #[test]
    fn l7_an_action_is_not_supervised() {
        assert_mcp_refused(
            &MCP.replace(
                "    source: { action: notify_vendor }\n    permissions: [clerk]\n",
                "    source: { action: notify_vendor }\n    permissions: [clerk]\n    approval: { by: [manager] }\n",
            ),
            &[],
            "tool `notify_vendor_tool` runs action `notify_vendor`: an action calls a handler outside the database, so a call of it cannot be approved and then run exactly once; publish the command that starts the work instead",
        );
    }

    #[test]
    fn l8_a_table_tool_has_no_condition() {
        assert_mcp_refused(
            &MCP.replace(
                "        approval:\n          by: [manager]\n",
                "        approval:\n          by: [manager]\n          when: { rule: sale_needs_a_manager, with: { price: { arg: price } } }\n",
            ),
            &[],
            "table tool `pets_update`: approval.when reads arguments by name, and a table tool's arguments are a filter and a set; publish a saved mutation whose variables carry the values the condition reads",
        );
    }

    #[test]
    fn l9_preview_names_declared_roles() {
        assert_mcp_refused(
            &MCP.replace(
                "preview:\n  permissions: [clerk]\n",
                "preview:\n  permissions: []\n",
            ),
            &[],
            "preview.permissions must name at least one role",
        );
        assert_mcp_refused(
            &MCP.replace("preview:\n  permissions: [clerk]\n", "preview: {}\n"),
            &[],
            "preview.permissions must name at least one role",
        );
        assert_mcp_refused(
            &MCP.replace(
                "preview:\n  permissions: [clerk]\n",
                "preview:\n  permissions: [clerk, x]\n",
            ),
            &[],
            "preview role `x` holds no permission anywhere in this deployment",
        );
    }

    /// The section that says how requests are kept and the tools that make
    /// them may live in different directories of one composition.
    #[test]
    fn approvals_and_the_supervised_tools_may_come_from_two_directories() {
        let base = deployment(&[]);
        assert!(
            !MCP.contains("approvals:"),
            "the base keeps no approvals: section"
        );
        let overlay = base.with_extension("overlay");
        let _ = std::fs::remove_dir_all(&overlay);
        for (rel, content) in [
            ("version.yaml", "version: 3\n"),
            ("databases/databases.yaml", "[]\n"),
            (
                "extends.yaml",
                &format!("extends:\n  - path: {}\n", base.display()),
            ),
            ("mcp.yaml", "approvals:\n  subject: X-Donat-User-Id\n"),
        ] {
            let path = overlay.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let metadata = load_metadata_dir(&overlay).expect("the composition loads");
        assert!(metadata.mcp.approvals.is_some());
    }

    #[test]
    fn l10_approvals_without_a_supervised_tool_is_refused() {
        let unsupervised = MCP
            .replace(
                "    approval:\n      by: [manager]\n      when:\n        rule: sale_needs_a_manager\n        with:\n          price: { arg: price }\n",
                "",
            )
            .replace("        approval:\n          by: [manager]\n", "");
        assert!(!unsupervised.contains("approval:"));
        assert_mcp_refused(
            &format!("{unsupervised}approvals:\n  subject: X-Donat-User-Id\n"),
            &[],
            "approvals: says how requests for approval are kept, but no tool declares approval:",
        );
        // Without the section, the same tools load.
        let root = deployment(&[("mcp.yaml", &unsupervised)]);
        assert!(load_metadata_dir(&root).is_ok());
    }

    #[test]
    fn l11_the_subject_names_a_person() {
        let with_subject = |subject: &str| format!("{MCP}approvals:\n  subject: {subject}\n");
        assert_mcp_refused(
            &with_subject("user_id"),
            &[],
            "approvals.subject `user_id` must be a session variable (X-Donat-…)",
        );
        for subject in [
            "X-Donat-Role",
            "x-hasura-role",
            "X-Donat-Default-Role",
            "X-Hasura-Allowed-Roles",
        ] {
            assert_mcp_refused(
                &with_subject(subject),
                &[],
                &format!(
                    "approvals.subject `{subject}` says which role a request acts in, not who is asking"
                ),
            );
        }
        let tenancy = "\
source: default
variable: X-Donat-Tenant-Id
key: tenant_id
registry:
  table: { schema: public, name: store }
  key: id
  status:
    column: status
    serving: [active]
";
        for subject in ["X-Donat-Tenant-Id", "x-hasura-tenant-id"] {
            assert_mcp_refused(
                &with_subject(subject),
                &[("tenancy.yaml", tenancy)],
                &format!(
                    "approvals.subject `{subject}` is the tenant of tenancy.yaml, not a person"
                ),
            );
        }
        // Without tenancy that name is a variable like any other.
        let root = deployment(&[("mcp.yaml", &with_subject("X-Donat-Tenant-Id"))]);
        assert!(load_metadata_dir(&root).is_ok());
    }

    #[test]
    fn l12_the_approval_table_may_not_be_tracked() {
        let tracked =
            format!("{DATABASES}    - table: {{ schema: donat, name: approval_request }}\n");
        let root = deployment(&[("databases/databases.yaml", &tracked)]);
        match load_metadata_dir(&root).expect_err("the deployment must be refused") {
            LoadError::Mcp { path, message } => {
                assert_eq!(path, root.join("databases"));
                assert_eq!(
                    message,
                    "table `donat.approval_request` is tracked in source `default`; it holds calls waiting for approval, and only the engine reads or writes it: remove it from the source's tables"
                );
            }
            other => panic!("unexpected error: {other}"),
        }
        // The table is the engine's whether or not anything is supervised.
        let root = deployment(&[("databases/databases.yaml", &tracked), ("mcp.yaml", "{}\n")]);
        assert!(matches!(
            load_metadata_dir(&root),
            Err(LoadError::Mcp { .. })
        ));
    }

    #[test]
    fn a_saved_document_reads_only_when_every_operation_is_a_query() {
        use super::saved_query_reads_only;
        assert!(saved_query_reads_only("query { pet { id } }"));
        assert!(saved_query_reads_only("{ pet { id } }"));
        assert!(!saved_query_reads_only(
            "mutation { delete_pet(where: {}) { affected_rows } }"
        ));
        assert!(!saved_query_reads_only(
            "query { pet { id } } mutation { x }"
        ));
        assert!(!saved_query_reads_only("subscription { pet { id } }"));
        assert!(!saved_query_reads_only("fragment F on pet { id }"));
        assert!(!saved_query_reads_only("not graphql"));
    }
}
