//! Actions under supervision (spec 014): what a deployment that publishes
//! `preview:` or a tool with `approval:` needs from the engine.
//!
//! [`SupervisionCatalog`] is compiled with every engine snapshot. It says, for
//! every published tool, whether a call of it can be previewed — run and
//! rolled back — and if not, why; for every supervised tool, the condition its
//! calls wait on, with the condition's rule and bindings proven against the
//! rule catalog and the saved query's variables; which calls each approver
//! role may decide; and the one source every waiting call is kept in.
//!
//! A call that waits for a person is kept in `donat.approval_request`, a table
//! the engine's own migrations create, in the database of the source the
//! supervised tools write — so that claiming a request and making the call it
//! holds can share one transaction. A deployment the engine could not supervise
//! as it declares does not start, and `donat validate` reports why.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use donat_catalog::Catalog;
use donat_metadata::supervision::{APPROVAL_TABLE_NAME, APPROVAL_TABLE_SCHEMA, supervised_tools};
use donat_metadata::{McpApproval, McpTableOperationKind, Metadata, SourceKind, role_admitted};
use donat_rules::{RuleCatalog, RuleType};
use donat_schema::{CompiledMultiSourceSchema, MultiSourcePlanner, Session};
use graphql_parser::query::{
    Definition, OperationDefinition, Selection, Type as GraphqlType, Value as GraphqlValue,
};
use serde_json::Value as Json;

mod approve;
mod decide;
mod preview;
mod request;
mod routes;
mod store;
mod sweep;

pub(crate) use approve::approve_call_def;
pub(crate) use decide::{
    call as call_decision, list_my_calls_def, list_pending_calls_def, reject_call_def,
};
pub(crate) use preview::{call as call_preview, tool_def as preview_tool_def};
pub(crate) use request::{approval_sentence, hold};
pub use routes::second_routes as supervised_write_routes;
use store::ApprovalStore;
pub use sweep::spawn as spawn_approval_sweep;
pub(crate) use sweep::{Swept, remove_expired as remove_expired_approvals};

/// The path a problem with an `approval:` block is reported under.
const APPROVAL_PATH: &str = "$.mcp.approval";
/// The path a problem with the `preview:` section is reported under.
const PREVIEW_PATH: &str = "$.mcp.preview";

/// What a call of one published tool does, as far as running it and undoing
/// it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    /// A write of one Postgres source: a table insert, update or delete, or a
    /// saved mutation whose every root is a table, function or command root
    /// of that source. It can be previewed.
    Write { source: String },
    /// A write of a source that is not Postgres.
    NotPostgres { source: String },
    /// A table query, or a saved query that holds no mutation.
    Reads,
    /// An action, or a saved mutation with an action root.
    Action,
    /// A saved mutation a remote schema answers.
    Remote,
    /// A saved document the engine cannot tell the effect of without planning
    /// it: one that does not parse, holds several operations, or names roots
    /// of no source or of several. Planning it says what is wrong.
    Unplannable,
    /// A tool of a company's MCP server (the gateway): a call is sent over
    /// HTTP, which no rollback undoes.
    Upstream,
}

/// One parameter of an approval condition, bound to an argument of the call.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConditionBinding {
    pub(crate) parameter: String,
    pub(crate) argument: String,
    /// The value an omitted argument takes: the saved query's default, else
    /// null for a nullable variable. Nothing for a required variable with no
    /// default: a call that omits it cannot be judged.
    pub(crate) default: Option<Json>,
    /// The parameter's type as rules.yaml spells it, without `!`: what a
    /// refusal says the argument must be.
    pub(crate) expected: String,
    /// For a `decimal` parameter, the most decimal places the call keeps of
    /// the argument — the fewest any column it writes, or compares with,
    /// holds. Nothing when the call keeps it as written. A value with more is
    /// refused: the condition would judge it as written and the database store
    /// it rounded, so `4999.995` would pass `amount >= 5000.00` and be kept as
    /// `5000.00`.
    pub(crate) places: Option<u32>,
}

/// `approval.when`, proven: a boolean rule whose every parameter is bound to
/// an argument of a type the parameter takes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Condition {
    pub(crate) rule: String,
    pub(crate) bindings: Vec<ConditionBinding>,
    /// The rule's description as one line of visible text: what an agent and
    /// an approver are told about why a call waits.
    pub(crate) description: Option<String>,
}

/// Why a condition could not be judged.
enum Unjudged {
    /// The rule is not in the deployment's rule catalog.
    NoRule,
    Rule(donat_rules::RuleError),
}

impl Condition {
    /// The rule over the call's arguments, an omitted one taking its default.
    fn evaluate(
        &self,
        rules: &RuleCatalog,
        arguments: &serde_json::Map<String, Json>,
    ) -> Result<bool, Unjudged> {
        let rule = rules.rule(&self.rule).ok_or(Unjudged::NoRule)?;
        let mut bindings = donat_rules::RuleBindings::new();
        for binding in &self.bindings {
            if let Some(value) = arguments
                .get(&binding.argument)
                .cloned()
                .or_else(|| binding.default.clone())
            {
                bindings.insert(binding.parameter.clone(), value);
            }
        }
        rules.evaluate_bool(rule, &bindings).map_err(Unjudged::Rule)
    }

    /// Whether a call with `arguments` waits: the rule over the bound
    /// arguments, an omitted one taking its default. An error is never read
    /// as false — a condition that cannot be judged refuses the call, with a
    /// sentence that says nothing was done.
    pub(crate) fn holds(
        &self,
        rules: &RuleCatalog,
        arguments: &serde_json::Map<String, Json>,
    ) -> Result<bool, String> {
        let argument = |parameter: &str| {
            self.bindings
                .iter()
                .find(|binding| binding.parameter == parameter)
        };
        self.evaluate(rules, arguments).map_err(|unjudged| match &unjudged {
            Unjudged::NoRule => format!(
                "approval rule `{}` is not in this deployment. Nothing was done.",
                self.rule
            ),
            Unjudged::Rule(error @ donat_rules::RuleError::InvalidBinding { name, .. }) => {
                match argument(name) {
                    Some(binding) => format!(
                        "argument `{}` cannot be read by approval rule `{}`: it must be {}. Nothing was done.",
                        binding.argument, self.rule, binding.expected
                    ),
                    None => format!(
                        "approval rule `{}` could not be judged: {error}. Nothing was done.",
                        self.rule
                    ),
                }
            }
            Unjudged::Rule(error @ donat_rules::RuleError::MissingBinding { name }) => {
                match argument(name) {
                    Some(binding) => format!(
                        "argument `{}` is required by approval rule `{}`. Nothing was done.",
                        binding.argument, self.rule
                    ),
                    None => format!(
                        "approval rule `{}` could not be judged: {error}. Nothing was done.",
                        self.rule
                    ),
                }
            }
            Unjudged::Rule(error) => format!(
                "approval rule `{}` could not be judged: {error}. Nothing was done.",
                self.rule
            ),
        })
    }

    /// Whether every argument the condition reads is one the call keeps
    /// exactly as the condition reads it: no more decimal places than its
    /// column holds. Asked before the condition is judged, at a call and at
    /// its preview; the refusal says nothing was done.
    pub(crate) fn kept_exactly(
        &self,
        arguments: &serde_json::Map<String, Json>,
    ) -> Result<(), String> {
        for binding in &self.bindings {
            let Some(places) = binding.places else {
                continue;
            };
            let value = arguments
                .get(&binding.argument)
                .or(binding.default.as_ref());
            let written = match value {
                Some(Json::Number(number)) => number.to_string(),
                Some(Json::String(text)) => text.clone(),
                _ => continue,
            };
            if decimal_places(&written).is_some_and(|written| written > u64::from(places)) {
                return Err(format!(
                    "argument `{}` has more decimal places than the call keeps (at most {places}). Nothing was done.",
                    binding.argument
                ));
            }
        }
        Ok(())
    }

    /// Whether the condition can still be judged for `arguments`, and if not,
    /// what the rule said. Its value does not matter here: asked when a call
    /// is approved, where only an error stops it.
    pub(crate) fn judgeable(
        &self,
        rules: &RuleCatalog,
        arguments: &serde_json::Map<String, Json>,
    ) -> Result<(), String> {
        match self.evaluate(rules, arguments) {
            Ok(_) => Ok(()),
            Err(Unjudged::NoRule) => Err(format!("rule `{}` is not in this deployment", self.rule)),
            Err(Unjudged::Rule(error)) => Err(error.to_string()),
        }
    }
}

/// One supervised tool's `approval:` block, compiled.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Approval {
    /// The roles that decide, as the block lists them.
    pub(crate) by: Vec<String>,
    pub(crate) condition: Option<Condition>,
}

/// What the engine compiled about one published tool.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToolSupervision {
    pub(crate) effect: Effect,
    pub(crate) approval: Option<Approval>,
}

/// Everything about supervision decided when the engine compiled its state.
/// Empty for a deployment without `mcp.yaml`.
#[derive(Debug, Default)]
pub(crate) struct SupervisionCatalog {
    /// Every published tool by name.
    tools: BTreeMap<String, ToolSupervision>,
    /// The roles `preview.permissions` names; empty without the section.
    preview_permissions: Vec<String>,
    /// For each approver role, the `(tool, requester role)` pairs it may
    /// decide: the tool's `by` admits the approver, its `permissions` admit
    /// the requester, and the two roles differ.
    eligible: BTreeMap<String, Vec<(String, String)>>,
    /// Where waiting calls are kept and the statements that keep them: there
    /// when some tool is supervised and the approval source's database was
    /// read.
    store: Option<ApprovalStore>,
}

impl SupervisionCatalog {
    /// What the engine compiled about the published tool `name`.
    pub(crate) fn tool(&self, name: &str) -> Option<&ToolSupervision> {
        self.tools.get(name)
    }

    /// Whether `preview.permissions` admits `role`.
    pub(crate) fn previews(&self, metadata: &Metadata, role: &str) -> bool {
        !self.preview_permissions.is_empty()
            && role_admitted(&self.preview_permissions, &metadata.inherited_roles, role)
    }

    /// The source every waiting call is kept in.
    #[cfg(test)]
    pub(crate) fn approval_source(&self) -> Option<&str> {
        self.store.as_ref().map(|store| store.source.as_str())
    }

    /// Where waiting calls are kept, and how.
    pub(crate) fn store(&self) -> Option<&ApprovalStore> {
        self.store.as_ref()
    }

    /// Whether a call by `role` can wait for approval: some supervised tool
    /// is published to it. Such a role is listed `list_my_calls`.
    pub(crate) fn asks(&self, metadata: &Metadata, role: &str) -> bool {
        supervised_tools(&metadata.mcp)
            .any(|(_, permissions, _)| role_admitted(permissions, &metadata.inherited_roles, role))
    }

    /// Whether `role` decides calls that wait: some supervised tool's
    /// `approval.by` admits it. Such a role is listed the approver tools.
    pub(crate) fn decides(&self, metadata: &Metadata, role: &str) -> bool {
        supervised_tools(&metadata.mcp)
            .any(|(_, _, approval)| role_admitted(&approval.by, &metadata.inherited_roles, role))
    }

    /// The `(tool, requester role)` pairs `approver` may decide, as two
    /// parallel lists — the shape the statements take them in.
    pub(crate) fn eligible_pairs(&self, approver: &str) -> (Vec<String>, Vec<String>) {
        self.eligible
            .get(approver)
            .map(|pairs| pairs.iter().cloned().unzip())
            .unwrap_or_default()
    }

    /// The roles whose people may decide a call of `tool` asked at
    /// `requester_role`: the roles a notification of the waiting call goes
    /// to. The requester's own role is never one of them.
    pub(crate) fn deciders_of(&self, tool: &str, requester_role: &str) -> Vec<String> {
        self.eligible
            .iter()
            .filter(|(_, pairs)| {
                pairs
                    .iter()
                    .any(|(name, requester)| name == tool && requester == requester_role)
            })
            .map(|(approver, _)| approver.clone())
            .collect()
    }

    /// The source waiting calls are kept in, when some tool is supervised and
    /// its database was read.
    pub(crate) fn store_source(&self) -> Option<&str> {
        self.store.as_ref().map(|store| store.source.as_str())
    }

    /// The tools published to `role` that can be previewed, in `tools/list`
    /// order: saved tools as `mcp.yaml` lists them, then table tool
    /// operations.
    pub(crate) fn previewable_tools<'a>(&self, metadata: &'a Metadata, role: &str) -> Vec<&'a str> {
        published_tools(metadata)
            .filter(|(_, permissions)| role_admitted(permissions, &metadata.inherited_roles, role))
            .map(|(name, _)| name)
            .filter(|name| {
                self.tools
                    .get(*name)
                    .is_some_and(|tool| matches!(tool.effect, Effect::Write { .. }))
            })
            .collect()
    }
}

/// Whether `metadata` publishes the tool `tool` to `role`.
pub(super) fn published_to(metadata: &Metadata, tool: &str, role: &str) -> bool {
    let inherited = &metadata.inherited_roles;
    metadata
        .mcp
        .tools
        .iter()
        .filter(|saved| saved.name == tool)
        .map(|saved| saved.permissions.as_slice())
        .chain(
            metadata
                .mcp
                .table_tools
                .iter()
                .flat_map(|entry| &entry.operations)
                .filter(|operation| operation.name == tool)
                .map(|operation| operation.permissions.as_slice()),
        )
        .any(|permissions| crate::mcp::mcp_role_allowed(permissions, inherited, role))
}

/// One call of a published tool, once its tool and arguments were checked:
/// the GraphQL document it runs.
pub(super) struct Call {
    /// The GraphQL document the tool runs.
    pub(super) query: String,
    pub(super) variables: serde_json::Map<String, Json>,
    /// A table tool's result is its one root's value; a saved tool's is the
    /// GraphQL `data`.
    pub(super) table_tool: bool,
}

pub(super) fn not_published(tool: &str, role: &str) -> String {
    format!("tool `{tool}` is not published to role `{role}`")
}

/// The tool `tool`'s own path from arguments to a GraphQL document, built for
/// `role`, with its own refusals: what `tools/call` does before it executes.
/// A table tool builds its document for the role — the columns it returns by
/// default are the ones the role may read.
pub(super) fn build_call(
    engine: &crate::state::Engine,
    role: &str,
    backend_request: bool,
    tool: &str,
    arguments: &Json,
) -> Result<Call, Json> {
    let metadata = &engine.metadata;
    let params = serde_json::json!({ "arguments": arguments });
    if let Some(saved) = metadata.mcp.tools.iter().find(|saved| saved.name == tool) {
        let variables = crate::mcp::tool_arbitrary_arguments(&params)
            .map_err(|message| crate::mcp::tool_err(message, None))?;
        let query = saved
            .source
            .saved_query
            .as_ref()
            .and_then(|source| crate::mcp::saved_query_text(metadata, source))
            .ok_or_else(|| crate::mcp::tool_err("configured saved query was not found", None))?;
        return Ok(Call {
            query: query.to_string(),
            variables: variables.as_object().cloned().unwrap_or_default(),
            table_tool: false,
        });
    }
    let (table, operation) = metadata
        .mcp
        .table_tools
        .iter()
        .flat_map(|entry| entry.operations.iter().map(move |op| (&entry.table, op)))
        .find(|(_, operation)| operation.name == tool)
        .ok_or_else(|| crate::mcp::tool_err(not_published(tool, role), None))?;
    let (query, variables) = crate::mcp::table_tool_gql(
        metadata,
        &engine.catalogs,
        table,
        operation.operation,
        &params,
        role,
        backend_request,
    )
    .map_err(|message| crate::mcp::tool_err(message, None))?;
    Ok(Call {
        query,
        variables,
        table_tool: true,
    })
}

impl Call {
    /// The tool's own refusal of a planner error: a saved tool attaches the
    /// GraphQL errors, a table tool does not.
    pub(super) fn refused(&self, body: Json) -> Json {
        if self.table_tool {
            crate::mcp::tool_err("graphql error", None)
        } else {
            crate::mcp::tool_err("graphql error", Some(body))
        }
    }

    /// What `tools/call` puts in `structuredContent` for the GraphQL `data`
    /// this call returned: a table tool's one root's value, a saved tool's
    /// `data`.
    pub(super) fn result_of(&self, data: Json) -> Json {
        if self.table_tool {
            return data
                .as_object()
                .and_then(|data| data.values().next().cloned())
                .unwrap_or(Json::Null);
        }
        data
    }
}

/// A call planned as one Postgres write: the roots of one source, rendered by
/// the caller inside a transaction it holds.
pub(super) struct PlannedWrite {
    pub(super) source: String,
    pub(super) roots: Vec<donat_ir::MutationRoot>,
    pub(super) response: Vec<donat_schema::QueryResponseSlot>,
}

/// Why a call could not be planned as one Postgres write.
pub(super) enum Unplanned {
    /// The planner's own refusal: the GraphQL errors body a live call gets.
    Refused(Json),
    /// It planned, and it is not one write of a Postgres source: a remote
    /// schema, an action, a read, nothing but `__typename`, or a file upload
    /// request — whose signed link works outside the database.
    NotAWrite,
}

/// Plan `call` exactly as a request is planned, as `session`, and run none of
/// it.
pub(super) async fn plan_write(
    state: &crate::state::SharedState,
    session: &Session,
    call: &Call,
) -> Result<PlannedWrite, Unplanned> {
    use crate::gql::{self, PlannedOperation};
    use donat_schema::MultiSourcePlan;
    let validation = |message: String| {
        Unplanned::Refused(serde_json::json!({ "errors": [{
            "extensions": { "path": "$", "code": "validation-failed" },
            "message": message,
        }] }))
    };
    if gql::query_too_deep(&call.query) {
        return Err(validation(format!(
            "query exceeds maximum nesting depth of {}",
            gql::MAX_QUERY_DEPTH
        )));
    }
    let document = graphql_parser::parse_query::<String>(&call.query)
        .map_err(|error| validation(format!("not a valid graphql query: {error}")))?
        .into_static();
    let (engine, plan) =
        match gql::plan_operation(state, session, false, &document, &call.variables, None).await {
            PlannedOperation::Planned { engine, plan } => (engine, plan),
            PlannedOperation::Answered(body) if body.get("errors").is_some() => {
                return Err(Unplanned::Refused(body));
            }
            PlannedOperation::Answered(_)
            | PlannedOperation::Remote { .. }
            | PlannedOperation::Action { .. } => return Err(Unplanned::NotAWrite),
        };
    let MultiSourcePlan::Mutation {
        source: Some(source),
        roots,
        response,
    } = plan
    else {
        return Err(Unplanned::NotAWrite);
    };
    let postgres = matches!(
        engine.runtimes.get(&source),
        Some(crate::state::SourceRuntime::Postgres { .. })
    );
    let uploads = roots
        .iter()
        .any(|root| matches!(root, donat_ir::MutationRoot::RequestFileUpload { .. }));
    if !postgres || uploads {
        return Err(Unplanned::NotAWrite);
    }
    Ok(PlannedWrite {
        source,
        roots,
        response,
    })
}

/// What the database said, for the log: its code and message when it is the
/// database's own error.
pub(super) fn database_error(error: tokio_postgres::Error) -> String {
    // The engine could not finish what the call needed: a journalled call
    // that ends here is an error, not a refusal.
    crate::journal::note_failure();
    match error.as_db_error() {
        Some(database) => format!("{}: {}", database.code().code(), database.message()),
        None => error.to_string(),
    }
}

/// The tenant a request speaks for: the claim `tenancy.yaml` declares, and
/// `''` in a deployment without tenancy — which no tenant can be, because an
/// empty claim is no claim. Nothing when the deployment is tenanted and the
/// request carries none.
pub(super) fn tenant_of(engine: &crate::state::Engine, session: &Session) -> Option<String> {
    match &engine.metadata.tenancy {
        Some(_) => crate::gql::session_tenant(engine, session),
        None => Some(String::new()),
    }
}

/// The planner's sentence for a tenanted deployment asked by nobody's tenant.
pub(super) fn no_tenant(engine: &crate::state::Engine) -> String {
    format!(
        "this deployment is tenanted and the request carries no {}. A tenant is read from a verified token and from nothing else.",
        engine
            .metadata
            .tenancy
            .as_ref()
            .map(|tenancy| tenancy.variable_key())
            .unwrap_or_default()
    )
}

/// Every published tool as `(name, permissions)`, in `tools/list` order.
fn published_tools(metadata: &Metadata) -> impl Iterator<Item = (&str, &[String])> {
    let saved = metadata
        .mcp
        .tools
        .iter()
        .map(|tool| (tool.name.as_str(), tool.permissions.as_slice()));
    let table = metadata
        .mcp
        .table_tools
        .iter()
        .flat_map(|entry| &entry.operations)
        .map(|operation| (operation.name.as_str(), operation.permissions.as_slice()));
    saved.chain(table)
}

/// One variable a saved operation declares.
#[derive(Debug)]
struct Variable {
    name: String,
    /// The type as the document writes it, `Int!` or `[String]`.
    written: String,
    /// The named type when the variable is not a list.
    named: Option<String>,
    non_null: bool,
    default: Option<Json>,
}

/// A saved document's one operation, as far as supervision reads it.
#[derive(Debug)]
struct SavedOperation {
    mutation: bool,
    /// The root field names, `__typename` left out; `None` when a root is a
    /// fragment, whose fields are not read here.
    roots: Option<Vec<String>>,
    variables: Vec<Variable>,
}

fn written_type(ty: &GraphqlType<'_, String>) -> String {
    match ty {
        GraphqlType::NamedType(name) => name.clone(),
        GraphqlType::ListType(inner) => format!("[{}]", written_type(inner)),
        GraphqlType::NonNullType(inner) => format!("{}!", written_type(inner)),
    }
}

fn constant_json(value: &GraphqlValue<'_, String>) -> Json {
    match value {
        GraphqlValue::Variable(_) | GraphqlValue::Null => Json::Null,
        GraphqlValue::Int(number) => number.as_i64().map_or(Json::Null, Json::from),
        GraphqlValue::Float(number) => {
            serde_json::Number::from_f64(*number).map_or(Json::Null, Json::Number)
        }
        GraphqlValue::String(text) => Json::String(text.clone()),
        GraphqlValue::Boolean(flag) => Json::Bool(*flag),
        GraphqlValue::Enum(symbol) => Json::String(symbol.clone()),
        GraphqlValue::List(items) => Json::Array(items.iter().map(constant_json).collect()),
        GraphqlValue::Object(fields) => Json::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), constant_json(value)))
                .collect(),
        ),
    }
}

/// The one operation of a saved document, or nothing when the document does
/// not parse or holds no operation or several.
fn saved_operation(query: &str) -> Option<SavedOperation> {
    let document = graphql_parser::parse_query::<String>(query).ok()?;
    let mut operations = document
        .definitions
        .iter()
        .filter_map(|definition| match definition {
            Definition::Operation(operation) => Some(operation),
            Definition::Fragment(_) => None,
        });
    let operation = operations.next()?;
    if operations.next().is_some() {
        return None;
    }
    let (mutation, selection, declared) = match operation {
        OperationDefinition::SelectionSet(selection) => (false, selection, &[][..]),
        OperationDefinition::Query(query) => (
            false,
            &query.selection_set,
            query.variable_definitions.as_slice(),
        ),
        OperationDefinition::Mutation(mutation) => (
            true,
            &mutation.selection_set,
            mutation.variable_definitions.as_slice(),
        ),
        OperationDefinition::Subscription(subscription) => (
            false,
            &subscription.selection_set,
            subscription.variable_definitions.as_slice(),
        ),
    };
    let roots = selection
        .items
        .iter()
        .map(|item| match item {
            Selection::Field(field) => Some(field.name.clone()),
            Selection::FragmentSpread(_) | Selection::InlineFragment(_) => None,
        })
        .collect::<Option<Vec<_>>>()
        .map(|roots| {
            roots
                .into_iter()
                .filter(|name| name != "__typename")
                .collect()
        });
    let variables = declared
        .iter()
        .map(|variable| {
            let (named, non_null) = match &variable.var_type {
                GraphqlType::NamedType(name) => (Some(name.clone()), false),
                GraphqlType::NonNullType(inner) => match inner.as_ref() {
                    GraphqlType::NamedType(name) => (Some(name.clone()), true),
                    _ => (None, true),
                },
                GraphqlType::ListType(_) => (None, false),
            };
            Variable {
                name: variable.name.clone(),
                written: written_type(&variable.var_type),
                named,
                non_null,
                default: variable.default_value.as_ref().map(constant_json),
            }
        })
        .collect();
    Some(SavedOperation {
        mutation,
        roots,
        variables,
    })
}

fn saved_query_text<'a>(
    metadata: &'a Metadata,
    source: &donat_metadata::McpSavedQuery,
) -> Option<&'a str> {
    crate::mcp::saved_query_text(metadata, source)
}

fn source_kind(metadata: &Metadata, source: &str) -> Option<SourceKind> {
    metadata
        .sources
        .iter()
        .find(|candidate| candidate.name == source)
        .map(|candidate| candidate.kind)
}

/// The effect of a write of `source`.
fn write_of(metadata: &Metadata, source: &str) -> Effect {
    if source_kind(metadata, source) == Some(SourceKind::Postgres) {
        Effect::Write {
            source: source.to_string(),
        }
    } else {
        Effect::NotPostgres {
            source: source.to_string(),
        }
    }
}

/// What a saved document does: [`Effect`], told from its roots.
fn saved_effect(
    metadata: &Metadata,
    compiled: &CompiledMultiSourceSchema,
    operation: Option<&SavedOperation>,
) -> Effect {
    let Some(operation) = operation else {
        return Effect::Unplannable;
    };
    if !operation.mutation {
        return Effect::Reads;
    }
    let Some(roots) = &operation.roots else {
        return Effect::Unplannable;
    };
    let mut sources = BTreeSet::new();
    for root in roots {
        if metadata.actions.iter().any(|action| action.name == *root) {
            return Effect::Action;
        }
        let source = metadata
            .commands
            .iter()
            .find(|command| command.name == *root)
            .map(|command| command.source.as_str())
            .or_else(|| compiled.standard_mutation_root_source(root));
        match source {
            Some(source) => {
                sources.insert(source.to_string());
            }
            None if !metadata.remote_schemas.is_empty() => return Effect::Remote,
            None => return Effect::Unplannable,
        }
    }
    let mut sources = sources.into_iter();
    match (sources.next(), sources.next()) {
        (Some(source), None) => write_of(metadata, &source),
        _ => Effect::Unplannable,
    }
}

/// The source that tracks `table`.
fn tracking_source<'a>(
    metadata: &'a Metadata,
    table: &donat_metadata::QualifiedTable,
) -> Option<&'a str> {
    metadata
        .sources
        .iter()
        .find(|source| {
            source.tables.iter().any(|entry| {
                entry.table.schema() == table.schema() && entry.table.name() == table.name()
            })
        })
        .map(|source| source.name.as_str())
}

/// How many decimal places a number written as `text` has that are not
/// trailing zeros: `399.995` has 3, `350.000` none, `1.5e-3` 4. Nothing for
/// text that is not a number — the condition's rule refuses that itself.
fn decimal_places(text: &str) -> Option<u64> {
    let text = text.trim();
    let text = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (mantissa, exponent) = match text.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i64>().ok()?),
        None => (text, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty()) || !digits(whole) || !digits(fraction) {
        return None;
    }
    let significant = i64::try_from(fraction.trim_end_matches('0').len()).ok()?;
    Some(u64::try_from((significant - exponent).max(0)).unwrap_or(0))
}

/// How many decimal places a write keeps of a value that reaches the column
/// `column` of `table`, or why that cannot be told. `Ok(None)` when it keeps
/// the value as written, and when the source's database was not read — a
/// `donat validate` of another source, where no call is answered.
fn column_places(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    table: &donat_metadata::QualifiedTable,
    column: &str,
) -> Result<Option<u32>, String> {
    let Some(source) = tracking_source(metadata, table) else {
        return Err(format!("`{}` is not tracked", table.name()));
    };
    let Some(catalog) = catalogs.get(source) else {
        return Ok(None);
    };
    let Some(info) = catalog
        .table(table.schema(), table.name())
        .and_then(|info| {
            info.columns
                .iter()
                .find(|candidate| candidate.name == column)
        })
    else {
        return Err(format!("`{}.{column}` is not a column", table.name()));
    };
    match info.pg_type.as_str() {
        "numeric" if info.pg_typmod < 0 => Ok(None),
        "numeric" => {
            let scale = i16::from_ne_bytes((((info.pg_typmod - 4) & 0xffff) as u16).to_ne_bytes());
            u32::try_from(scale)
                .map(Some)
                .map_err(|_| format!("column `{}.{column}` rounds to tens or more", table.name()))
        }
        "int2" | "int4" | "int8" => Ok(Some(0)),
        "text" | "varchar" | "bpchar" | "json" | "jsonb" => Ok(None),
        other => Err(format!(
            "column `{}.{column}` is {other}, which keeps no fixed number of decimal places",
            table.name()
        )),
    }
}

/// The fewer of two bounds on decimal places, nothing being no bound.
fn fewer(left: Option<u32>, right: Option<u32>) -> Option<u32> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (bound, None) | (None, bound) => bound,
    }
}

/// Whether `value`, serialized, holds `{ "arg": argument }` anywhere.
fn mentions_argument(value: &Json, argument: &str) -> bool {
    match value {
        Json::Object(fields) => {
            (fields.len() == 1 && fields.get("arg").and_then(Json::as_str) == Some(argument))
                || fields
                    .values()
                    .any(|field| mentions_argument(field, argument))
        }
        Json::Array(items) => items.iter().any(|item| mentions_argument(item, argument)),
        _ => false,
    }
}

/// How many decimal places the command `command` keeps of its argument
/// `argument`: the fewest any column holds that a step writes it into, looks a
/// row up by, or filters on. A guard, an assertion, a condition and a result
/// read it as written. Anything else that carries it — a row set, a
/// projection, a decision table, a process it starts or signals — is not
/// followed, and is why the places cannot be told.
fn command_argument_places(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    command: &donat_metadata::Command,
    argument: &str,
) -> Result<Option<u32>, String> {
    use donat_metadata::{CommandStepOperation as Op, CommandValue};
    let declared = command
        .arguments
        .iter()
        .find(|candidate| candidate.name == argument)
        .map(|candidate| {
            candidate
                .type_
                .trim_end_matches('!')
                .trim()
                .to_ascii_lowercase()
        });
    let mut places = match declared.as_deref() {
        Some("int" | "bigint" | "integer" | "smallint") => Some(0),
        _ => None,
    };
    let columns = |table: &donat_metadata::QualifiedTable,
                   values: &std::collections::BTreeMap<String, CommandValue>|
     -> Result<Option<u32>, String> {
        let mut places = None;
        for (column, value) in values {
            if matches!(value, CommandValue::Argument { arg } if arg == argument) {
                places = fewer(places, column_places(metadata, catalogs, table, column)?);
            }
        }
        Ok(places)
    };
    for step in &command.steps {
        let kept = match &step.operation {
            Op::SelectOne { select_one } => columns(&select_one.table, &select_one.by)?,
            Op::SelectMany { select_many } => columns(&select_many.table, &select_many.by)?,
            Op::Insert { insert } => columns(&insert.table, &insert.object)?,
            Op::InsertWhen { insert_when } => columns(&insert_when.table, &insert_when.object)?,
            Op::Update { update } => fewer(
                columns(&update.table, &update.predicate)?,
                columns(&update.table, &update.set)?,
            ),
            Op::UpdateWhen { update_when } => fewer(
                columns(&update_when.table, &update_when.predicate)?,
                columns(&update_when.table, &update_when.set)?,
            ),
            Op::Delete { delete } => columns(&delete.table, &delete.predicate)?,
            Op::Assert { .. } | Op::AssertWhen { .. } => None,
            other => {
                let carried = serde_json::to_value(other)
                    .is_ok_and(|value| mentions_argument(&value, argument));
                if carried {
                    return Err(format!(
                        "command `{}` hands it to step `{}`, which the engine does not follow",
                        command.name, step.name
                    ));
                }
                None
            }
        };
        places = fewer(places, kept);
    }
    let effects = serde_json::to_value(&command.effects)
        .is_ok_and(|value| mentions_argument(&value, argument));
    if effects {
        return Err(format!(
            "command `{}` hands it to a process, which the engine does not follow",
            command.name
        ));
    }
    Ok(places)
}

/// The keys of a table root's arguments that take a row's columns as their
/// own keys, value by value.
const ROW_ARGUMENTS: [&str; 5] = ["object", "objects", "_set", "_inc", "pk_columns"];

/// How many decimal places the table write behind the root field `field`
/// keeps of a value at `path` of its arguments — `["_set", "price"]`,
/// `["where", "price", "_gte"]` — or why that cannot be told.
fn table_root_places(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    field: &str,
    path: &[String],
) -> Result<Option<u32>, String> {
    let entry = metadata
        .sources
        .iter()
        .flat_map(|source| &source.tables)
        .find(|entry| {
            let roots = donat_schema::crud_roots(entry);
            let custom = |key: &str, default: String| {
                entry
                    .configuration
                    .as_ref()
                    .and_then(|configuration| configuration.custom_root_fields.get(key).cloned())
                    .unwrap_or(default)
            };
            [
                custom("insert_one", format!("{}_one", roots.insert)),
                custom("update_by_pk", format!("{}_by_pk", roots.update)),
                custom("update_many", format!("{}_many", roots.update)),
                custom("delete_by_pk", format!("{}_by_pk", roots.delete)),
                roots.insert,
                roots.update,
                roots.delete,
            ]
            .iter()
            .any(|root| root == field)
        })
        .ok_or_else(|| format!("mutation field `{field}` is not a table's"))?;
    let column = match path {
        [argument, column] if ROW_ARGUMENTS.contains(&argument.as_str()) => column.as_str(),
        [argument, rest @ ..] if argument == "where" => {
            let mut keys = rest
                .iter()
                .skip_while(|key| matches!(key.as_str(), "_and" | "_or" | "_not"));
            match (keys.next(), keys.all(|key| key.starts_with('_'))) {
                (Some(column), true) => column.as_str(),
                _ => return Err(format!("`{field}` reads it where no column takes it")),
            }
        }
        _ => return Err(format!("`{field}` reads it where no column takes it")),
    };
    let column = donat_schema::column_db_name(entry, column);
    column_places(metadata, catalogs, &entry.table, &column)
}

/// Every place `$variable` is used in `value`, as the object keys that lead
/// to it.
fn variable_uses(
    value: &GraphqlValue<'_, String>,
    variable: &str,
    path: &mut Vec<String>,
    uses: &mut Vec<Vec<String>>,
) {
    match value {
        GraphqlValue::Variable(name) if name == variable => uses.push(path.clone()),
        GraphqlValue::List(items) => {
            for item in items {
                variable_uses(item, variable, path, uses);
            }
        }
        GraphqlValue::Object(fields) => {
            for (key, field) in fields {
                path.push(key.clone());
                variable_uses(field, variable, path, uses);
                path.pop();
            }
        }
        _ => {}
    }
}

/// How many decimal places the saved mutation `query` keeps of its variable
/// `variable`: the fewest any use of it holds. `Ok(None)` when every use
/// keeps it as written, or nothing uses it.
fn argument_places(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    query: &str,
    variable: &str,
) -> Result<Option<u32>, String> {
    let Ok(document) = graphql_parser::parse_query::<String>(query) else {
        return Ok(None);
    };
    let mut places = None;
    for definition in &document.definitions {
        let Definition::Operation(OperationDefinition::Mutation(mutation)) = definition else {
            continue;
        };
        for item in &mutation.selection_set.items {
            let Selection::Field(field) = item else {
                continue;
            };
            let mut uses = Vec::new();
            for (name, value) in &field.arguments {
                let mut path = vec![name.clone()];
                variable_uses(value, variable, &mut path, &mut uses);
            }
            if uses.is_empty() {
                continue;
            }
            if let Some(command) = metadata
                .commands
                .iter()
                .find(|command| command.name == field.name)
            {
                for path in &uses {
                    let [argument] = path.as_slice() else {
                        return Err(format!(
                            "command `{}` takes it inside an argument",
                            command.name
                        ));
                    };
                    places = fewer(
                        places,
                        command_argument_places(metadata, catalogs, command, argument)?,
                    );
                }
                continue;
            }
            for path in &uses {
                places = fewer(
                    places,
                    table_root_places(metadata, catalogs, &field.name, path)?,
                );
            }
        }
    }
    Ok(places)
}

/// The rule type a GraphQL variable of the named type binds as, exactly:
/// spec 014 §4.2.
fn rule_type_of(named: &str, rules: &RuleCatalog) -> Option<RuleType> {
    Some(match named {
        "Int" => RuleType::Int,
        "bigint" => RuleType::Int64,
        "Float" | "numeric" => RuleType::Decimal,
        "String" => RuleType::String,
        "Boolean" => RuleType::Bool,
        "uuid" => RuleType::Uuid,
        "date" => RuleType::Date,
        "timestamptz" | "timestamp" => RuleType::Timestamp,
        other => match rules.declared_type(other) {
            Some(declared @ RuleType::Enum { .. }) => declared.clone(),
            _ => return None,
        },
    })
}

/// Prove one tool's `approval.when` and compile it, or say the first thing
/// wrong with it (E1–E7).
fn compile_condition(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    rules: &RuleCatalog,
    tool: &str,
    approval: &McpApproval,
    saved: Option<(&str, &[Variable])>,
) -> Result<Option<Condition>, String> {
    let variables = saved.map(|(_, variables)| variables);
    let Some(when) = &approval.when else {
        return Ok(None);
    };
    let declared = metadata
        .rules
        .rules
        .iter()
        .find(|rule| rule.name == when.rule);
    let (Some(declared), Some(compiled)) = (declared, rules.rule(&when.rule)) else {
        return Err(format!(
            "tool `{tool}`: approval.when names rule `{}`, which rules.yaml does not declare",
            when.rule
        ));
    };
    if compiled.result != RuleType::Bool {
        return Err(format!(
            "tool `{tool}`: approval.when rule `{}` returns {}; an approval condition returns bool!",
            when.rule,
            declared.result.trim()
        ));
    }
    if let Some(parameter) = compiled
        .bindings
        .keys()
        .find(|parameter| !when.with.contains_key(*parameter))
    {
        return Err(format!(
            "tool `{tool}`: approval.when does not bind parameter `{parameter}` of rule `{}`",
            when.rule
        ));
    }
    if let Some(extra) = when
        .with
        .keys()
        .find(|parameter| !compiled.bindings.contains_key(*parameter))
    {
        return Err(format!(
            "tool `{tool}`: approval.when binds `{extra}`, which rule `{}` does not take",
            when.rule
        ));
    }
    // A saved document whose variables cannot be read declares nothing to
    // check a binding against; the call path refuses it.
    let variables = variables.unwrap_or(&[]);
    let mut bindings = Vec::new();
    for (parameter, reference) in &when.with {
        let Some(variable) = variables
            .iter()
            .find(|variable| variable.name == reference.arg)
        else {
            let names = variables
                .iter()
                .map(|variable| variable.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "tool `{tool}`: approval.when binds parameter `{parameter}` to argument `{}`, which the saved query does not declare (declared: {names})",
                reference.arg
            ));
        };
        let expected = &compiled.bindings[parameter];
        let (inner, parameter_nullable) = match expected {
            RuleType::Nullable(inner) => (inner.as_ref(), true),
            other => (other, false),
        };
        let spelled = declared
            .parameters
            .get(parameter)
            .map_or_else(String::new, |spelling| spelling.trim().to_string());
        let matches = variable
            .named
            .as_deref()
            .and_then(|named| rule_type_of(named, rules))
            .is_some_and(|bound| bound == *inner);
        if !matches {
            return Err(format!(
                "tool `{tool}`: argument `{}` is {}, and parameter `{parameter}` of rule `{}` is {spelled}",
                variable.name, variable.written, when.rule
            ));
        }
        if !variable.non_null && !parameter_nullable {
            return Err(format!(
                "tool `{tool}`: argument `{}` may be null, and parameter `{parameter}` of rule `{}` is {spelled}",
                variable.name, when.rule
            ));
        }
        // E14: a decimal the condition reads is judged as the call keeps it.
        let places = match (*inner == RuleType::Decimal, saved) {
            (true, Some((query, _))) => {
                argument_places(metadata, catalogs, query, &variable.name).map_err(|why| {
                    format!(
                        "tool `{tool}`: approval.when binds parameter `{parameter}` to argument `{}`, and the engine cannot tell how many decimal places the call keeps of it: {why}. Bind it to an argument the call writes into, or compares with, a numeric or integer column",
                        variable.name
                    )
                })?
            }
            _ => None,
        };
        bindings.push(ConditionBinding {
            places,
            parameter: parameter.clone(),
            argument: variable.name.clone(),
            default: variable
                .default
                .clone()
                .or_else(|| (!variable.non_null).then_some(Json::Null)),
            expected: spelled.trim_end_matches('!').to_string(),
        });
    }
    Ok(Some(Condition {
        rule: when.rule.clone(),
        bindings,
        description: declared
            .description
            .as_deref()
            .and_then(crate::mcp::context::one_line),
    }))
}

/// Whether `role` may call the mutation root `field`: what the planner checks
/// before it plans the root's arguments. A root no source answers is not one
/// the role may call.
fn may_call_root(planner: Option<&MultiSourcePlanner<'_>>, role: &str, field: &str) -> bool {
    let session = Session {
        role: role.to_string(),
        vars: HashMap::new(),
        backend_request: false,
    };
    planner
        .and_then(|planner| planner.mutation_root_permitted(field, &session))
        .unwrap_or(false)
}

/// Whether `role` holds a permission in `list`: an entry of its own, or of a
/// role it is composed of.
fn holds<T>(metadata: &Metadata, list: &[donat_metadata::PermissionEntry<T>], role: &str) -> bool {
    let roles: Vec<String> = list.iter().map(|entry| entry.role.clone()).collect();
    role_admitted(&roles, &metadata.inherited_roles, role)
}

/// Compile the supervision catalog of one snapshot, or every reason the
/// deployment cannot be supervised as it declares, each with the path it is
/// reported under.
///
/// `compiled` is the snapshot's schema: which source a saved mutation's
/// roots belong to, and which mutation fields an approver role's schema has,
/// are read from it.
pub(crate) fn compile(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    rules: &RuleCatalog,
    compiled: &CompiledMultiSourceSchema,
) -> Result<SupervisionCatalog, Vec<(&'static str, String)>> {
    let mut problems = Vec::new();
    let declared_roles = donat_metadata::declared_roles(metadata);
    let inherited = &metadata.inherited_roles;
    let mut tools = BTreeMap::new();
    let mut operations: HashMap<&str, Option<SavedOperation>> = HashMap::new();

    for tool in &metadata.mcp.tools {
        let effect = if tool.source.action.is_some() {
            Effect::Action
        } else {
            let operation = tool
                .source
                .saved_query
                .as_ref()
                .and_then(|source| saved_query_text(metadata, source))
                .and_then(saved_operation);
            let effect = saved_effect(metadata, compiled, operation.as_ref());
            operations.insert(tool.name.as_str(), operation);
            effect
        };
        tools.insert(
            tool.name.clone(),
            ToolSupervision {
                effect,
                approval: None,
            },
        );
    }
    for entry in &metadata.mcp.table_tools {
        let source = tracking_source(metadata, &entry.table);
        for operation in &entry.operations {
            let effect = match (operation.operation, source) {
                (McpTableOperationKind::Query, _) => Effect::Reads,
                (_, Some(source)) => write_of(metadata, source),
                (_, None) => Effect::Unplannable,
            };
            tools.insert(
                operation.name.clone(),
                ToolSupervision {
                    effect,
                    approval: None,
                },
            );
        }
    }

    for upstream in &metadata.mcp.upstreams {
        for tool in &upstream.tools {
            tools.insert(
                tool.name.clone(),
                ToolSupervision {
                    effect: Effect::Upstream,
                    approval: None,
                },
            );
        }
    }

    // Every supervised tool: its condition, the source it writes, and
    // whether each of its approvers could make the call.
    let mut upstream_supervised: Option<&str> = None;
    let mut written: Vec<(&str, String)> = Vec::new();
    let planner = MultiSourcePlanner::from_compiled(metadata, catalogs, compiled).ok();
    for (name, _, approval) in supervised_tools(&metadata.mcp) {
        let query = metadata
            .mcp
            .tools
            .iter()
            .find(|tool| tool.name == name)
            .and_then(|tool| tool.source.saved_query.as_ref())
            .and_then(|source| saved_query_text(metadata, source));
        let saved = operations
            .get(name)
            .and_then(Option::as_ref)
            .map(|operation| (query.unwrap_or(""), operation.variables.as_slice()));
        let condition = match compile_condition(metadata, catalogs, rules, name, approval, saved) {
            Ok(condition) => condition,
            Err(problem) => {
                problems.push((APPROVAL_PATH, problem));
                None
            }
        };
        let effect = tools.get(name).map(|tool| tool.effect.clone());
        match &effect {
            Some(Effect::Write { source }) => written.push((name, source.clone())),
            Some(Effect::NotPostgres { source }) => problems.push((
                APPROVAL_PATH,
                format!(
                    "tool `{name}` writes source `{source}`, which is not Postgres; a call that waits for approval is kept, and run, in Postgres"
                ),
            )),
            Some(Effect::Remote) => problems.push((
                APPROVAL_PATH,
                format!(
                    "tool `{name}` is answered by a remote schema; a call that waits for approval is kept, and run, in Postgres"
                ),
            )),
            _ => {}
        }
        let approvers = declared_roles
            .iter()
            .filter(|role| role_admitted(&approval.by, inherited, role));
        let table_operation = metadata.mcp.table_tools.iter().find_map(|entry| {
            entry
                .operations
                .iter()
                .find(|operation| operation.name == name)
                .map(|operation| (entry, operation.operation))
        });
        let upstream_tool = metadata
            .mcp
            .upstreams
            .iter()
            .flat_map(|upstream| &upstream.tools)
            .find(|tool| tool.name == name);
        if upstream_tool.is_some() {
            upstream_supervised.get_or_insert(name);
        }
        for approver in approvers {
            // An upstream call is the requester's, made with the deployment's
            // account or their own, never the approver's: there is nothing the
            // approver must be able to make themselves.
            let refusal = if upstream_tool.is_some() {
                None
            } else if let Some((entry, kind)) = table_operation {
                let table = metadata
                    .sources
                    .iter()
                    .flat_map(|source| &source.tables)
                    .find(|candidate| {
                        candidate.table.schema() == entry.table.schema()
                            && candidate.table.name() == entry.table.name()
                    });
                let (holds_it, word) = match (table, kind) {
                    (Some(table), McpTableOperationKind::Insert) => (
                        holds(metadata, &table.insert_permissions, approver),
                        "insert",
                    ),
                    (Some(table), McpTableOperationKind::Update) => (
                        holds(metadata, &table.update_permissions, approver),
                        "update",
                    ),
                    (Some(table), McpTableOperationKind::Delete) => (
                        holds(metadata, &table.delete_permissions, approver),
                        "delete",
                    ),
                    _ => (true, ""),
                };
                (!holds_it).then(|| {
                    format!(
                        "table tool `{name}`: approver role `{approver}` may not make this call: it holds no {word} permission on `{}`",
                        entry.table.name()
                    )
                })
            } else if let Some(roots) = operations
                .get(name)
                .and_then(Option::as_ref)
                .and_then(|operation| operation.roots.as_ref())
            {
                roots.iter().find(|root| !may_call_root(planner.as_ref(), approver, root)).map(|root| {
                    format!(
                        "tool `{name}`: approver role `{approver}` may not make this call: mutation field `{root}` is not in its schema"
                    )
                })
            } else {
                None
            };
            if let Some(refusal) = refusal {
                problems.push((APPROVAL_PATH, refusal));
            }
        }
        if let Some(tool) = tools.get_mut(name) {
            tool.approval = Some(Approval {
                by: approval.by.clone(),
                condition,
            });
        }
    }

    // One source keeps every waiting call: the tenanted one, in a tenanted
    // deployment. An upstream tool writes no source of its own, so where it
    // is the only kind supervised, its calls are kept in the tenanted source,
    // or in the deployment's only Postgres source.
    if written.is_empty()
        && let Some(name) = upstream_supervised
    {
        let postgres: Vec<&str> = metadata
            .sources
            .iter()
            .filter(|source| source.kind == donat_metadata::SourceKind::Postgres)
            .map(|source| source.name.as_str())
            .collect();
        match (&metadata.tenancy, postgres.as_slice()) {
            (Some(tenancy), _) => written.push((name, tenancy.source.clone())),
            (None, [only]) => written.push((name, (*only).to_string())),
            (None, _) => problems.push((
                APPROVAL_PATH,
                format!(
                    "upstream tool `{name}` waits for approval, and this deployment has no single Postgres source to keep the request in"
                ),
            )),
        }
    }
    let mut approval_source = None;
    if let Some((first, source)) = written.first() {
        if let Some((other, other_source)) =
            written.iter().find(|(_, candidate)| candidate != source)
        {
            problems.push((
                APPROVAL_PATH,
                format!(
                    "every tool with approval: writes one source: `{first}` writes `{source}` and `{other}` writes `{other_source}`"
                ),
            ));
        } else if let Some(tenancy) = metadata
            .tenancy
            .as_ref()
            .filter(|tenancy| tenancy.source != *source)
        {
            problems.push((
                APPROVAL_PATH,
                format!(
                    "tool `{first}` writes source `{source}`; in a tenanted deployment a call that waits for approval is kept in the tenanted source `{}`",
                    tenancy.source
                ),
            ));
        } else {
            approval_source = Some(source.clone());
            if let Some(catalog) = catalogs.get(source.as_str()) {
                // The table, and its later columns: a database migrated
                // before the reason a person gives (spec 017), or before why
                // an approval made nothing (ADR api-surfaces/034), has the
                // one and not the other.
                let missing = match catalog.table(APPROVAL_TABLE_SCHEMA, APPROVAL_TABLE_NAME) {
                    None => Some(format!("{APPROVAL_TABLE_SCHEMA}.{APPROVAL_TABLE_NAME}")),
                    Some(table) => ["reason", "not_made"]
                        .into_iter()
                        .find(|name| !table.columns.iter().any(|column| column.name == *name))
                        .map(|name| {
                            format!(
                                "the column {name} of {APPROVAL_TABLE_SCHEMA}.{APPROVAL_TABLE_NAME}"
                            )
                        }),
                };
                if let Some(missing) = missing {
                    problems.push((
                        APPROVAL_PATH,
                        format!(
                            "approval on tool `{first}` needs {missing} in source `{source}`, which the engine's migrations create: run donat migrate --migrations-dir /usr/share/donat/migrations"
                        ),
                    ));
                }
            }
        }
    }

    // A role `preview:` names that could preview nothing was named for
    // nothing.
    let preview_permissions = metadata
        .mcp
        .preview
        .as_ref()
        .map(|preview| preview.permissions.clone())
        .unwrap_or_default();
    for role in &preview_permissions {
        let previews_something = published_tools(metadata).any(|(name, permissions)| {
            role_admitted(permissions, inherited, role)
                && tools
                    .get(name)
                    .is_some_and(|tool| matches!(tool.effect, Effect::Write { .. }))
        });
        if !previews_something {
            problems.push((
                PREVIEW_PATH,
                format!("preview role `{role}` is published no tool that can be previewed"),
            ));
        }
    }

    // Who may decide what.
    let mut eligible: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for approver in &declared_roles {
        for (name, permissions, approval) in supervised_tools(&metadata.mcp) {
            if !role_admitted(&approval.by, inherited, approver) {
                continue;
            }
            for requester in declared_roles
                .iter()
                .filter(|role| *role != approver && role_admitted(permissions, inherited, role))
            {
                eligible
                    .entry(approver.clone())
                    .or_default()
                    .push((name.to_string(), requester.clone()));
            }
        }
    }

    // Where the waiting calls are kept, and the statements that keep them.
    let store = match approval_source
        .as_deref()
        .map(|source| ApprovalStore::compile(metadata, catalogs, source))
        .transpose()
    {
        Ok(store) => store.flatten(),
        Err(problem) => {
            problems.push((APPROVAL_PATH, problem));
            None
        }
    };

    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(SupervisionCatalog {
        tools,
        preview_permissions,
        eligible,
        store,
    })
}

/// Why a deployment may not start with `unauthorized_role` as the role its
/// unauthenticated requests run as, when a supervised tool is published to it
/// or an approver list admits it.
///
/// A request for approval belongs to a person, and so does a decision. A
/// request nothing authenticated is nobody in particular.
pub fn unauthorized_approval_role(
    metadata: &Metadata,
    unauthorized_role: Option<&str>,
) -> Option<String> {
    let role = unauthorized_role?;
    let inherited = &metadata.inherited_roles;
    for (name, permissions, approval) in supervised_tools(&metadata.mcp) {
        if role_admitted(permissions, inherited, role) {
            return Some(format!(
                "tool `{name}` waits for approval and is published to `{role}`, the role an unauthenticated request runs as; a request for approval belongs to a person"
            ));
        }
        if role_admitted(&approval.by, inherited, role) {
            return Some(format!(
                "approval.by of tool `{name}` admits `{role}`, the role an unauthenticated request runs as; an approval is a person's decision"
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests;
