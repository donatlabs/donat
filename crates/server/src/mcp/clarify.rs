//! Asking the person for an argument their agent left out (spec 017 §5,
//! slice 2).
//!
//! A published saved query declares its arguments as GraphQL variables. One
//! that is non-null and has no default must be given. When an agent calls the
//! tool without it, and the person's client can ask them (form elicitation,
//! MCP 2026-07-28), the engine asks the person for it instead of refusing —
//! the value comes from the person, not from the model guessing. Declined,
//! nothing is called. A client that cannot ask is answered as before: GraphQL
//! refuses the missing variable.
//!
//! Only what a form can hold is asked: a string, a number, an integer or a
//! boolean. A list or an object is never asked for. And only for a tool with
//! no `approval:`: a supervised call may ask its person to confirm, and two
//! questions in a row would need state the engine does not issue
//! (`requestState`), so a supervised tool's missing argument stays a refusal.

use graphql_parser::query::{Definition, OperationDefinition, Type};
use serde_json::{Map as JsonMap, Value as Json, json};

use super::protocol::{self, Answer};

/// The key the engine asks under, in `inputRequests`, and reads the answer
/// from, in `inputResponses`.
pub(crate) const ARGUMENTS_INPUT: &str = "arguments";

/// A required variable a form can ask for: its name and its JSON type.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Required {
    name: String,
    kind: &'static str,
}

/// The JSON type a form asks a GraphQL scalar as, or none for what a form
/// cannot hold.
fn form_kind(scalar: &str) -> Option<&'static str> {
    match scalar {
        "Int" | "smallint" | "integer" | "bigint" | "int2" | "int4" | "int8" => Some("integer"),
        "Float" | "numeric" | "float4" | "float8" | "real" | "double precision" => Some("number"),
        "Boolean" | "boolean" | "bool" => Some("boolean"),
        // Scalars a person types as text. Anything else — an input object, a
        // filter, json or jsonb, a name this list does not know — is never
        // asked for: as text it would fail, or be kept as a string.
        "String" | "ID" | "uuid" | "date" | "time" | "timetz" | "timestamp" | "timestamptz"
        | "citext" | "bpchar" | "varchar" | "text" | "interval" | "inet" | "money" => {
            Some("string")
        }
        _ => None,
    }
}

/// The most characters one text answer may take.
const MAX_TEXT_CHARS: usize = 1024;

/// The GraphQL `Int` is 32 bits.
const INT_RANGE: std::ops::RangeInclusive<i64> = -2_147_483_648..=2_147_483_647;

/// The variables of `query` that must be given: non-null, with no default.
/// `None` beside a name says a form could not hold it.
fn required(query: &str) -> Vec<(String, Option<&'static str>)> {
    let Ok(document) = graphql_parser::parse_query::<String>(query) else {
        return Vec::new();
    };
    // A document of several operations is not one call's contract.
    let operations = document
        .definitions
        .iter()
        .filter(|definition| matches!(definition, Definition::Operation(_)))
        .count();
    if operations != 1 {
        return Vec::new();
    }
    let mut found = Vec::new();
    for definition in document.definitions {
        let Definition::Operation(operation) = definition else {
            continue;
        };
        let variables = match operation {
            OperationDefinition::Query(query) => query.variable_definitions,
            OperationDefinition::Mutation(mutation) => mutation.variable_definitions,
            _ => continue,
        };
        for variable in variables {
            if variable.default_value.is_some() {
                continue;
            }
            if let Type::NonNullType(inner) = variable.var_type {
                let kind = match *inner {
                    Type::NamedType(name) if name == "Int" => Some("int32"),
                    Type::NamedType(name) => form_kind(&name),
                    _ => None,
                };
                found.push((variable.name, kind));
            }
        }
    }
    found
}

/// What becomes of a call with arguments missing.
#[derive(Debug, PartialEq)]
pub(crate) enum Clarification {
    /// Nothing is missing, or nobody can be asked: the call goes on as it is.
    Proceed(Json),
    /// The `input_required` result that asks.
    Ask(Json),
    /// The person declined: the result that says nothing was called.
    Declined(Json),
}

/// For a call of `tool` (a saved query `query`, described by `descriptions`)
/// with `arguments`: go on, ask, or stop.
pub(crate) fn clarify(
    tool: &str,
    query: &str,
    descriptions: &std::collections::BTreeMap<String, String>,
    arguments: Json,
) -> Clarification {
    let Some(elicitation) = protocol::form_elicitation() else {
        return Clarification::Proceed(arguments);
    };
    let given = |args: &Json, name: &str| args.get(name).is_some_and(|value| !value.is_null());
    let missing: Vec<(String, Option<&'static str>)> = required(query)
        .into_iter()
        .filter(|(name, _)| !given(&arguments, name))
        .collect();
    // Nothing to ask, or something no form can hold: as before.
    if missing.is_empty() || missing.iter().any(|(_, kind)| kind.is_none()) {
        return Clarification::Proceed(arguments);
    }
    let missing: Vec<Required> = missing
        .into_iter()
        .map(|(name, kind)| Required {
            name,
            kind: kind.expect("checked above"),
        })
        .collect();
    match protocol::answer(&elicitation.responses, ARGUMENTS_INPUT) {
        // Not an error — the person chose — as a declined approval is not.
        Answer::Declined => Clarification::Declined(json!({
            "content": [{
                "type": "text",
                "text": format!(
                    "Nothing was called: the user did not give {}. Do not call {tool} again for it unless the user asks you to.",
                    names(&missing)
                )
            }],
            "structuredContent": {
                "arguments": {
                    "status": "not_given",
                    "missing": missing.iter().map(|required| required.name.clone()).collect::<Vec<_>>(),
                }
            },
            "isError": false,
        })),
        Answer::Accepted(content) => match fill(arguments, &missing, &content) {
            Ok(filled) => Clarification::Proceed(filled),
            Err(problem) => {
                Clarification::Ask(question(tool, &missing, descriptions, Some(&problem)))
            }
        },
        Answer::Unanswered => Clarification::Ask(question(tool, &missing, descriptions, None)),
    }
}

fn names(missing: &[Required]) -> String {
    missing
        .iter()
        .map(|required| format!("`{}`", required.name))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `arguments` with the person's answers in, each of the type asked.
fn fill(
    mut arguments: Json,
    missing: &[Required],
    content: &JsonMap<String, Json>,
) -> Result<Json, String> {
    let object = match arguments.as_object_mut() {
        Some(object) => object,
        None => {
            arguments = Json::Object(JsonMap::new());
            arguments.as_object_mut().expect("just made")
        }
    };
    for required in missing {
        let value = match (required.kind, content.get(&required.name)) {
            (_, None | Some(Json::Null)) => {
                return Err(format!("`{}` is needed.", required.name));
            }
            ("string", Some(Json::String(text)))
                if !text.trim().is_empty() && text.trim().chars().count() <= MAX_TEXT_CHARS =>
            {
                Json::String(text.trim().to_string())
            }
            ("int32", Some(Json::Number(number)))
                if number
                    .as_f64()
                    .is_some_and(|n| n.fract() == 0.0 && INT_RANGE.contains(&(n as i64))) =>
            {
                json!(number.as_f64().expect("a number") as i64)
            }
            ("integer", Some(Json::Number(number))) if number.as_i64().is_some() => {
                Json::Number(number.clone())
            }
            ("integer", Some(Json::Number(number)))
                if number
                    .as_f64()
                    .is_some_and(|n| n.fract() == 0.0 && n.abs() < 9.0e15) =>
            {
                json!(number.as_f64().expect("a number") as i64)
            }
            ("number", Some(Json::Number(number))) => Json::Number(number.clone()),
            ("boolean", Some(Json::Bool(flag))) => Json::Bool(*flag),
            _ => {
                let kind = match required.kind {
                    "int32" => "an integer from -2147483648 to 2147483647",
                    "integer" => "an integer",
                    "number" => "a number",
                    "boolean" => "true or false",
                    _ => "text, at most 1024 characters",
                };
                return Err(format!("`{}` must be {kind}.", required.name));
            }
        };
        object.insert(required.name.clone(), value);
    }
    Ok(arguments)
}

/// The question: which arguments, for which tool, each as the tool's own
/// declaration describes it.
fn question(
    tool: &str,
    missing: &[Required],
    descriptions: &std::collections::BTreeMap<String, String>,
    problem: Option<&str>,
) -> Json {
    let mut properties = JsonMap::new();
    for required in missing {
        let mut property = match required.kind {
            "int32" => {
                json!({ "type": "integer", "minimum": INT_RANGE.start(), "maximum": INT_RANGE.end() })
            }
            "string" => json!({ "type": "string", "maxLength": MAX_TEXT_CHARS }),
            kind => json!({ "type": kind }),
        };
        property["title"] = json!(required.name);
        if let Some(description) = descriptions.get(&required.name) {
            property["description"] = json!(description);
        }
        properties.insert(required.name.clone(), property);
    }
    let message = format!(
        "{}Your agent needs {} to call {tool}.",
        problem
            .map(|problem| format!("{problem} "))
            .unwrap_or_default(),
        names(missing)
    );
    protocol::ask_form(
        ARGUMENTS_INPUT,
        &message,
        json!({
            "type": "object",
            "properties": properties,
            "required": missing.iter().map(|required| required.name.clone()).collect::<Vec<_>>(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_required_variable_is_non_null_without_a_default() {
        let found = required(
            "query Pets($category: String!, $limit: Int! = 10, $minimum: numeric!, $tags: [String!]!, $note: String) { pet { id } }",
        );
        assert_eq!(
            found,
            vec![
                ("category".to_string(), Some("string")),
                ("minimum".to_string(), Some("number")),
                ("tags".to_string(), None),
            ]
        );
        assert!(required("not graphql").is_empty());
        // An input object or json is never text to a form; Int is 32 bits.
        assert_eq!(
            required("query Q($w: pets_bool_exp!, $p: jsonb!, $n: Int!) { pet { id } }"),
            vec![
                ("w".to_string(), None),
                ("p".to_string(), None),
                ("n".to_string(), Some("int32"))
            ]
        );
        // Several operations: not one call's contract.
        assert!(required("query A($a: String!) { a } query B($b: String!) { b }").is_empty());
    }

    #[test]
    fn an_answer_is_filled_in_as_the_type_asked() {
        let missing = vec![
            Required {
                name: "category".into(),
                kind: "string",
            },
            Required {
                name: "limit".into(),
                kind: "integer",
            },
        ];
        let content = json!({ "category": "  dogs ", "limit": 5.0 });
        let filled = fill(
            json!({ "other": 1 }),
            &missing,
            content.as_object().unwrap(),
        )
        .unwrap();
        assert_eq!(
            filled,
            json!({ "other": 1, "category": "dogs", "limit": 5 })
        );
        let content = json!({ "category": "dogs", "limit": "five" });
        assert_eq!(
            fill(json!({}), &missing, content.as_object().unwrap()).unwrap_err(),
            "`limit` must be an integer."
        );
        let content = json!({ "category": " " });
        assert_eq!(
            fill(json!({}), &missing, content.as_object().unwrap()).unwrap_err(),
            "`category` must be text, at most 1024 characters."
        );
    }

    #[tokio::test]
    async fn only_a_client_that_can_ask_is_asked() {
        let query = "query Pets($category: String!) { pet { id } }";
        let descriptions = std::collections::BTreeMap::from([(
            "category".to_string(),
            "The category's name.".to_string(),
        )]);
        assert_eq!(
            clarify("pets", query, &descriptions, json!({})),
            Clarification::Proceed(json!({}))
        );
        let form = protocol::Elicitation {
            form: true,
            url: false,
            responses: JsonMap::new(),
        };
        let asked = protocol::eliciting(Some(form), async {
            clarify("pets", query, &descriptions, json!({}))
        })
        .await;
        let Clarification::Ask(asked) = asked else {
            panic!("{asked:?}")
        };
        let params = &asked["inputRequests"]["arguments"]["params"];
        assert_eq!(
            params["message"],
            json!("Your agent needs `category` to call pets.")
        );
        assert_eq!(params["requestedSchema"]["required"], json!(["category"]));
        assert_eq!(
            params["requestedSchema"]["properties"]["category"]["description"],
            json!("The category's name.")
        );
    }
}
