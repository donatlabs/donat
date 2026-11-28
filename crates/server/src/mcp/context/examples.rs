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
//! Nothing is planned or executed, so this does not prove the call returns
//! rows; an application test that makes the call does.

use std::collections::HashMap;

use donat_catalog::Catalog;
use donat_metadata::{KnowledgeExample, Metadata};
use graphql_parser::query::{Definition, OperationDefinition, Type};
use serde_json::{Map as JsonMap, Value as Json, json};

/// Prove one example, adding a sentence to `problems` for everything about it
/// a live call would be refused for.
pub(super) fn prove(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
    example: &KnowledgeExample,
    problems: &mut Vec<String>,
) {
    let id = &example.id;
    let tool = &example.tool;
    // What `tools/call` receives for this example.
    let params = json!({
        "name": tool,
        "arguments": Json::Object(example.arguments.clone()),
    });

    if let Some(saved) = metadata.mcp.tools.iter().find(|saved| saved.name == *tool) {
        if let Err(message) = crate::mcp::tool_arbitrary_arguments(&params) {
            problems.push(format!(
                "{id}: tool `{tool}` refuses these arguments: {message}"
            ));
            return;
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
            check_variables(id, tool, &variables, &example.arguments, problems);
        }
        return;
    }

    let operation = metadata
        .mcp
        .table_tools
        .iter()
        .flat_map(|entry| entry.operations.iter().map(move |op| (entry, op)))
        .find(|(_, operation)| operation.name == *tool);
    // A tool nothing publishes is the metadata loader's to refuse.
    let Some((entry, operation)) = operation else {
        return;
    };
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
        return;
    }
    for (index, role) in example.roles.iter().enumerate() {
        if example.roles[..index].contains(role) {
            continue;
        }
        // An agent session is never a backend request.
        if let Err(message) = crate::mcp::table_tool_gql(
            metadata,
            catalogs,
            &entry.table,
            operation.operation,
            &params,
            role,
            false,
        ) {
            problems.push(format!(
                "{id}: tool `{tool}` refuses these arguments for role `{role}`: {message}"
            ));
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
    id: &str,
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
                "{id}: tool `{tool}` has no argument `{argument}` (declared: {declared})"
            ));
        }
    }
    for variable in variables {
        match arguments.get(&variable.name) {
            None if variable.kind.required() && !variable.has_default => problems.push(format!(
                "{id}: tool `{tool}` requires argument `{}`",
                variable.name
            )),
            None => {}
            Some(value) => {
                if let Some(expected) = variable.kind.mismatch(value) {
                    problems.push(format!(
                        "{id}: argument `{}` of tool `{tool}` must be {expected}",
                        variable.name
                    ));
                }
            }
        }
    }
}
