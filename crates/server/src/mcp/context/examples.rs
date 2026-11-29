//! A worked example is a call its tool accepts, proven when it is deployed.
//!
//! An example pairs a question with a published tool and the arguments to
//! call it with. An agent will send that call as it is written, so a call the
//! tool refuses is an example that teaches a mistake. Each one is therefore
//! put through what a live call goes through, short of executing it:
//!
//! - a **table tool** builds its GraphQL with the builder the call path runs,
//!   once for every role the example names — so a filter on a column a role
//!   cannot select, an operator that does not exist, or a `limit` above a
//!   role's ceiling is refused here in the words the caller would be sent;
//! - a **saved query** or an **action** has its arguments checked against the
//!   variables it declares: every argument is one of them, none that is
//!   required is missing, and a value has the JSON kind its GraphQL type
//!   takes.
//!
//! - a call to **`query_cube`** goes through that tool's own argument parser
//!   and the cube's own validator, once for every role the example names — so
//!   a measure the cube does not have, a filter value its dimension cannot
//!   hold, or a cube the role may not query is refused here in the words the
//!   caller would be sent.
//!
//! Nothing is planned or executed, so this does not prove the call returns
//! rows; an application test that makes the call does.
//!
//! A role the file names is proven, and a refusal stops the deployment. A
//! role the file only admits — an inherited role over a named one — is asked
//! the same question when its view is built ([`admissible`]), and is not
//! shown a call it would be refused.

use std::collections::HashMap;

use donat_catalog::Catalog;
use donat_metadata::{KnowledgeExample, Metadata};
use graphql_parser::query::{Definition, OperationDefinition, Type};
use serde_json::{Map as JsonMap, Value as Json, json};

/// What `tools/call` receives for a call of `tool` with `arguments`.
fn call_params(tool: &str, arguments: &JsonMap<String, Json>) -> Json {
    json!({
        "name": tool,
        "arguments": Json::Object(arguments.clone()),
    })
}

/// The published table tool of this name, with the table it is on.
fn table_tool<'a>(
    metadata: &'a Metadata,
    tool: &str,
) -> Option<(
    &'a donat_metadata::McpTableTool,
    &'a donat_metadata::McpTableOperation,
)> {
    metadata
        .mcp
        .table_tools
        .iter()
        .flat_map(|entry| entry.operations.iter().map(move |op| (entry, op)))
        .find(|(_, operation)| operation.name == tool)
}

/// What a table tool answers `role` when it is sent this call, when that is a
/// refusal. Nothing when the call would be built — or when the table's
/// columns were not read, and there is nothing to build it against.
fn table_tool_refusal(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    entry: &donat_metadata::McpTableTool,
    operation: &donat_metadata::McpTableOperation,
    arguments: &JsonMap<String, Json>,
    role: &str,
) -> Option<String> {
    // `donat validate` reads one database. A table another source tracks has
    // no columns to build a call against, and its examples are proven where
    // every source is introspected: at boot.
    let tracked_unread = metadata.sources.iter().any(|source| {
        source.tables.iter().any(|tracked| {
            tracked.table.schema() == entry.table.schema()
                && tracked.table.name() == entry.table.name()
        }) && catalogs
            .get(&source.name)
            .and_then(|catalog| catalog.table(entry.table.schema(), entry.table.name()))
            .is_none()
    });
    if tracked_unread {
        return None;
    }
    // An agent session is never a backend request.
    crate::mcp::table_tool_gql(
        metadata,
        catalogs,
        &entry.table,
        operation.operation,
        &call_params(&operation.name, arguments),
        role,
        false,
    )
    .err()
}

/// Whether an example's call is to `query_cube`: the one engine-owned tool a
/// worked example may name. It points at a declared metric instead of
/// restating it.
pub(super) fn asks_a_cube(example: &KnowledgeExample) -> bool {
    example.tool == donat_metadata::QUERY_CUBE
}

/// What `query_cube` answers `role` when it is sent `arguments`, when that is
/// a refusal.
fn cube_refusal(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    arguments: &JsonMap<String, Json>,
    role: &str,
) -> Option<String> {
    crate::mcp::metrics::example_refusal(metadata, catalogs, arguments, role)
}

/// Whether the call an example shows is one its tool accepts from `role`.
///
/// This is the proof [`prove`] makes for each role the file names, asked for
/// one role: a table tool builds its GraphQL as that role, and `query_cube`
/// looks for the cube in that role's view. What a saved query or an action is
/// held to is the same for every role, and [`prove`] has reported it.
pub(super) fn admissible(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    example: &KnowledgeExample,
    role: &str,
) -> bool {
    if asks_a_cube(example) {
        return cube_refusal(metadata, catalogs, &example.arguments, role).is_none();
    }
    table_tool(metadata, &example.tool).is_none_or(|(entry, operation)| {
        table_tool_refusal(
            metadata,
            catalogs,
            entry,
            operation,
            &example.arguments,
            role,
        )
        .is_none()
    })
}

/// Whether what `tool` is held to is the same whoever calls it: a saved query
/// or an action, whose arguments are checked against the variables it
/// declares. A table tool is asked role by role.
fn same_for_every_role(metadata: &Metadata, tool: &str) -> bool {
    metadata.mcp.tools.iter().any(|saved| saved.name == tool)
}

/// Every reason a live call of `tool` with `arguments`, by `role`, would be
/// refused, each a sentence that names the tool. Empty when it would be
/// accepted.
///
/// This is the one proof of a tool call. A worked example is put through it
/// for every role its file names, when the deployment is built; a pair an
/// agent stores is put through it for the caller's role, when it is stored.
/// Whether the tool is published to the role at all is the caller's to check:
/// a tool nothing publishes is refused nothing here. `query_cube` is the one
/// engine-owned tool proven here, and it is asked for the cube in the role's
/// view, so a cube the role may not query is refused.
pub(super) fn prove_call(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    tool: &str,
    arguments: &JsonMap<String, Json>,
    role: &str,
) -> Vec<String> {
    let mut problems = Vec::new();
    if tool == donat_metadata::QUERY_CUBE {
        if let Some(message) = cube_refusal(metadata, catalogs, arguments, role) {
            problems.push(format!(
                "tool `{tool}` refuses these arguments for role `{role}`: {message}"
            ));
        }
        return problems;
    }
    if let Some(saved) = metadata.mcp.tools.iter().find(|saved| saved.name == tool) {
        if let Err(message) = crate::mcp::tool_arbitrary_arguments(&call_params(tool, arguments)) {
            problems.push(format!("tool `{tool}` refuses these arguments: {message}"));
            return problems;
        }
        let variables = if let Some(source) = &saved.source.saved_query {
            crate::mcp::saved_query_text(metadata, source).and_then(saved_query_variables)
        } else {
            saved
                .source
                .action
                .as_ref()
                .and_then(|name| metadata.actions.iter().find(|action| action.name == *name))
                .and_then(action_variables)
        };
        // A document that does not parse, or that holds several operations,
        // declares nothing this can check; the call path reports it.
        if let Some(variables) = variables {
            check_variables(tool, &variables, arguments, &mut problems);
        }
        return problems;
    }
    if let Some((entry, operation)) = table_tool(metadata, tool)
        && let Some(message) =
            table_tool_refusal(metadata, catalogs, entry, operation, arguments, role)
    {
        problems.push(format!(
            "tool `{tool}` refuses these arguments for role `{role}`: {message}"
        ));
    }
    problems
}

/// Prove one example, adding a sentence to `problems` for everything about it
/// a live call would be refused for: [`prove_call`] for every role the file
/// names, each sentence under the file's id.
pub(super) fn prove(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    example: &KnowledgeExample,
    problems: &mut Vec<String>,
) {
    let id = &example.id;
    let mut prove_for = |role: &str| {
        problems.extend(
            prove_call(metadata, catalogs, &example.tool, &example.arguments, role)
                .into_iter()
                .map(|problem| format!("{id}: {problem}")),
        );
    };
    if same_for_every_role(metadata, &example.tool) {
        // Said once, not once for each role the file names.
        prove_for(example.roles.first().map_or("", String::as_str));
        return;
    }
    for (index, role) in example.roles.iter().enumerate() {
        if !example.roles[..index].contains(role) {
            prove_for(role);
        }
    }
}

/// One variable a saved query or an action declares.
struct Variable {
    name: String,
    kind: Kind,
    has_default: bool,
}

/// A GraphQL type reference, as far as a JSON value can be held against it.
enum Kind {
    Named(String),
    List(Box<Kind>),
    NonNull(Box<Kind>),
}

impl Kind {
    fn of(declared: &Type<'_, String>) -> Self {
        match declared {
            Type::NamedType(name) => Self::Named(name.clone()),
            Type::ListType(item) => Self::List(Box::new(Self::of(item))),
            Type::NonNullType(inner) => Self::NonNull(Box::new(Self::of(inner))),
        }
    }

    /// What a value of this type must be, when `value` is not one — in the
    /// words that finish "must be …". Only the built-in scalars and lists are
    /// held to anything: a custom scalar or an input object is the GraphQL
    /// layer's to judge.
    fn mismatch(&self, value: &Json) -> Option<String> {
        match self {
            Self::NonNull(inner) if value.is_null() => Some(inner.singular()),
            Self::NonNull(inner) => inner.mismatch(value),
            _ if value.is_null() => None,
            Self::List(item) => match value {
                Json::Array(items) if items.iter().all(|value| item.mismatch(value).is_none()) => {
                    None
                }
                _ => Some(self.singular()),
            },
            Self::Named(name) => {
                let fits = match name.as_str() {
                    "Int" => value.is_i64() || value.is_u64(),
                    "Float" => value.is_number(),
                    "String" => value.is_string(),
                    "ID" => value.is_string() || value.is_i64() || value.is_u64(),
                    "Boolean" => value.is_boolean(),
                    _ => true,
                };
                (!fits).then(|| self.singular())
            }
        }
    }

    fn singular(&self) -> String {
        match self {
            Self::NonNull(inner) => inner.singular(),
            Self::List(item) => format!("a list of {}", item.plural()),
            Self::Named(name) => match name.as_str() {
                "Int" => "an integer",
                "Float" => "a number",
                "String" => "a string",
                "ID" => "a string or an integer",
                "Boolean" => "a boolean",
                _ => "a value",
            }
            .to_string(),
        }
    }

    fn plural(&self) -> String {
        match self {
            Self::NonNull(inner) => inner.plural(),
            Self::List(item) => format!("lists of {}", item.plural()),
            Self::Named(name) => match name.as_str() {
                "Int" => "integers",
                "Float" => "numbers",
                "String" => "strings",
                "ID" => "strings or integers",
                "Boolean" => "booleans",
                _ => "values",
            }
            .to_string(),
        }
    }

    fn required(&self) -> bool {
        matches!(self, Self::NonNull(_))
    }
}

/// The variables of the one operation a saved document holds.
fn saved_query_variables(query: &str) -> Option<Vec<Variable>> {
    let document = graphql_parser::parse_query::<String>(query).ok()?;
    let mut operations = document
        .definitions
        .iter()
        .filter_map(|definition| match definition {
            Definition::Operation(operation) => Some(operation),
            Definition::Fragment(_) => None,
        });
    let operation = operations.next()?;
    // A saved query is called without an operation name, so a document with
    // two operations has no one variable list.
    if operations.next().is_some() {
        return None;
    }
    let declared = match operation {
        OperationDefinition::SelectionSet(_) => return Some(Vec::new()),
        OperationDefinition::Query(query) => &query.variable_definitions,
        OperationDefinition::Mutation(mutation) => &mutation.variable_definitions,
        OperationDefinition::Subscription(subscription) => &subscription.variable_definitions,
    };
    Some(
        declared
            .iter()
            .map(|variable| Variable {
                name: variable.name.clone(),
                kind: Kind::of(&variable.var_type),
                has_default: variable.default_value.is_some(),
            })
            .collect(),
    )
}

/// An action's arguments as the variables its tool call passes: the call path
/// declares one variable per argument, with the argument's own type.
fn action_variables(action: &donat_metadata::ActionEntry) -> Option<Vec<Variable>> {
    if action.definition.arguments.is_empty() {
        return Some(Vec::new());
    }
    let declarations: Vec<String> = action
        .definition
        .arguments
        .iter()
        .map(|argument| format!("${}: {}", argument.name, argument.type_))
        .collect();
    saved_query_variables(&format!(
        "query ({}) {{ __typename }}",
        declarations.join(", ")
    ))
}

fn check_variables(
    tool: &str,
    variables: &[Variable],
    arguments: &JsonMap<String, Json>,
    problems: &mut Vec<String>,
) {
    for argument in arguments.keys() {
        if !variables.iter().any(|variable| variable.name == *argument) {
            let declared = if variables.is_empty() {
                "none".to_string()
            } else {
                variables
                    .iter()
                    .map(|variable| variable.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            problems.push(format!(
                "tool `{tool}` has no argument `{argument}` (declared: {declared})"
            ));
        }
    }
    for variable in variables {
        match arguments.get(&variable.name) {
            None if variable.kind.required() && !variable.has_default => problems.push(format!(
                "tool `{tool}` requires argument `{}`",
                variable.name
            )),
            None => {}
            Some(value) => {
                if let Some(expected) = variable.kind.mismatch(value) {
                    problems.push(format!(
                        "argument `{}` of tool `{tool}` must be {expected}",
                        variable.name
                    ));
                }
            }
        }
    }
}
