//! The five context tools: what an agent asks before it calls a business tool.
//!
//! `get_instructions` returns the rules of the business, `recall_queries` and
//! `list_stored_queries` the worked examples — each a question paired with the
//! published tool call that answers it — and `describe_schema` and
//! `get_context` the data those tools work on, in words. A deployment
//! publishes all five with the `context:` section of `mcp.yaml`, to the roles
//! that section names, and each answers from the caller's [`RoleView`]: a
//! rule, an example, a table or a column outside it is not redacted, it is
//! absent.
//!
//! The two that return worked examples return two kinds on one scale: what an
//! analyst wrote in a knowledge file, and — for a role whose agent may store
//! ([`super::memory`]) — what the caller's own agent stored. Every row says
//! which it is, in `source`; the two are scored alike, and on an equal score
//! the hand-written one comes first.
//!
//! The readable result is in `content` as well as in `structuredContent`.
//! A business tool keeps database values out of `content`, because rows are
//! untrusted; what these tools return is what the deployment declared at
//! deploy time — or what the caller's own agent stored, served to nobody
//! else — and a client that ignores `structuredContent` has only `content` to
//! give its model.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use donat_metadata::{
    KnowledgeExample, McpContext,
    knowledge::{AGENT_SOURCE, CONTEXT_TOOL_NAMES},
};
use serde_json::{Map as JsonMap, Value as Json, json};

use super::schema_text::{self, Context, ItemType, SchemaItem};
use super::search::{self, Document, Question};
use super::{ContextCatalog, RoleView};
use crate::mcp::{MCP_MAX_TOOL_RESULT_BYTES, json_encoded_len, tool_arguments, tool_err};

/// The longest question a search takes, in bytes, once trimmed.
const MAX_QUESTION_BYTES: usize = 512;
/// How many worked examples `recall_queries` returns unless asked otherwise.
const DEFAULT_RECALL_LIMIT: usize = 3;
/// How many schema items `get_context` returns unless asked otherwise.
const DEFAULT_CONTEXT_LIMIT: usize = 5;
/// The most either search returns.
const MAX_SEARCH_LIMIT: usize = 20;
/// The most `list_stored_queries` is asked for. A deployment holds no more
/// worked examples than this.
const MAX_LIST_LIMIT: usize = 1000;
/// The source of a worked example whose file names none.
const DEFAULT_SOURCE: &str = "user";

/// The two tools that return worked examples, and so the two that read what
/// an agent stored.
pub(super) const RECALL_QUERIES: &str = "recall_queries";
pub(super) const LIST_STORED_QUERIES: &str = "list_stored_queries";

/// What `recall_queries` says of itself to every role.
const RECALL_DESCRIPTION: &str = "Recall worked examples similar to a question. Each match pairs a question with the tool call that answers it: call `tool` with `arguments`, adjusted to the question at hand, and read its `notes` when it has any. Matches are ranked by the words they share with the question. Returns {\"matches\": [...]}.";
/// And what it adds for a role whose agent may store.
const RECALL_STORED: &str = " Examples written for this deployment have the source their file names, or \"user\"; queries you stored have the source \"agent\".";
/// What the `source` of `list_stored_queries` filters by, for every role.
const SOURCE_DESCRIPTION: &str =
    "Only the examples from this source. An example that names none has the source \"user\".";
/// And for a role whose agent may store.
const SOURCE_DESCRIPTION_STORED: &str = "Only the examples from this source. An example that names none has the source \"user\"; a query you stored has the source \"agent\".";

/// What `initialize` tells a client about the context tools: the order to call
/// them in.
const WORKFLOW: &str = "\
Follow this workflow to answer a question with this server's tools:
1. Call `describe_schema`, or `get_context` with the question, to understand the data the tools work on.
2. Call `get_instructions` for business rules that affect how to interpret the data.
3. Call `recall_queries` for worked examples similar to the question, or `list_stored_queries` to browse all of them.
4. Call the tool the example or the schema points to, with arguments shaped like the example's.";

/// The `instructions` of the `initialize` result: the engine's workflow, then
/// what the deployment added. `initialize` is answered before a session is
/// resolved, so every word of it is public.
///
/// A deployment that also publishes the metric tools has one more step, after
/// these four. Without them the text is the same, byte for byte.
pub(super) fn initialize_instructions(context: &McpContext, metrics: bool) -> String {
    let workflow = if metrics {
        format!("{WORKFLOW}\n5. {}", crate::mcp::metrics::WORKFLOW_STEP)
    } else {
        WORKFLOW.to_string()
    };
    match context.instructions.as_deref() {
        Some(own) if !own.is_empty() => format!("{workflow}\n\n{own}"),
        _ => workflow,
    }
}

/// The annotations every read-only context tool carries.
pub(super) fn annotations_json(title: &str) -> Json {
    annotations(title)
}

fn annotations(title: &str) -> Json {
    json!({
        "title": title,
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

fn object_schema(properties: Json, required: &[&str]) -> Json {
    let mut schema = json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": false
    });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

fn question_schema(description: &str) -> Json {
    json!({
        "type": "string",
        "minLength": 1,
        "maxLength": MAX_QUESTION_BYTES,
        "description": description
    })
}

/// The properties a worked example is returned with, by both tools that
/// return one. `notes` is there when the example's file has a body; `source`
/// and `path` say where the example came from, whichever tool returns it.
fn example_properties() -> JsonMap<String, Json> {
    let mut properties = JsonMap::new();
    for name in ["nl_query", "tool"] {
        properties.insert(name.to_string(), json!({ "type": "string" }));
    }
    properties.insert("arguments".to_string(), json!({ "type": "object" }));
    for name in ["tags", "notes", "source", "path"] {
        properties.insert(name.to_string(), json!({ "type": "string" }));
    }
    properties
}

/// The definitions of the five tools as `tools/list` gives them, in the order
/// they are listed: before every tool the deployment published.
///
/// `cubes` is whether the deployment publishes the metric tools: where it
/// does, a schema item may be one of the four kinds a cube adds, and
/// `get_context` says so. Without them the definitions are what they were.
///
/// `stores` is whether the role's agent may store. What a row looks like does
/// not depend on it — every match and every listed query has a `source` —
/// but only such a role is told of the source `agent`: a role that cannot
/// store is never served a row that has it.
pub(crate) fn tool_defs(cubes: bool, stores: bool) -> Vec<Json> {
    let item_types = ItemType::names(cubes);
    let mut recalled = example_properties();
    recalled.insert("score".to_string(), json!({ "type": "integer" }));
    let stored = example_properties();
    let recall_description = if stores {
        format!("{RECALL_DESCRIPTION}{RECALL_STORED}")
    } else {
        RECALL_DESCRIPTION.to_string()
    };
    let source_description = if stores {
        SOURCE_DESCRIPTION_STORED
    } else {
        SOURCE_DESCRIPTION
    };

    let defs = vec![
        json!({
            "name": "get_instructions",
            "description": "Return the business rules that apply to your role, as Markdown: how this deployment wants its data read and its questions answered. Read them before you answer a question. Returns {\"instructions\": \"...\"}.",
            "annotations": annotations("Get Instructions"),
            "inputSchema": object_schema(json!({}), &[]),
            "outputSchema": object_schema(
                json!({ "instructions": { "type": "string" } }),
                &["instructions"],
            )
        }),
        json!({
            "name": RECALL_QUERIES,
            "description": recall_description,
            "annotations": annotations("Recall Queries"),
            "inputSchema": object_schema(
                json!({
                    "question": question_schema("The question to find examples for, in the user's own words."),
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_SEARCH_LIMIT,
                        "default": DEFAULT_RECALL_LIMIT,
                        "description": "The most examples to return."
                    }
                }),
                &["question"],
            ),
            "outputSchema": object_schema(
                json!({
                    "matches": {
                        "type": "array",
                        "items": object_schema(
                            Json::Object(recalled),
                            &["nl_query", "tool", "arguments", "tags", "source", "path", "score"],
                        )
                    }
                }),
                &["matches"],
            )
        }),
        json!({
            "name": LIST_STORED_QUERIES,
            "description": "List every worked example your role may read, each a question paired with the tool call that answers it and the `notes` its author left, optionally only those from one `source`. Unlike recall_queries, which returns the few most similar to a question, this lists them all. Returns {\"queries\": [...]}.",
            "annotations": annotations("List Stored Queries"),
            "inputSchema": object_schema(
                json!({
                    "source": {
                        "type": "string",
                        "description": source_description
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_LIST_LIMIT,
                        "description": "The most examples to return. All of them when omitted."
                    }
                }),
                &[],
            ),
            "outputSchema": object_schema(
                json!({
                    "queries": {
                        "type": "array",
                        "items": object_schema(
                            Json::Object(stored),
                            &["nl_query", "tool", "arguments", "tags", "source", "path"],
                        )
                    }
                }),
                &["queries"],
            )
        }),
        json!({
            "name": "describe_schema",
            "description": "Return the data the tools listed here work on, as plain text: each table (a \"model\") with its columns, their types and descriptions, and the relationships between tables. It covers only what your role can reach through those tools. Returns {\"schema\": \"...\"}.",
            "annotations": annotations("Describe Schema"),
            "inputSchema": object_schema(json!({}), &[]),
            "outputSchema": object_schema(json!({ "schema": { "type": "string" } }), &["schema"])
        }),
        json!({
            "name": "get_context",
            "description": "Return the part of the schema relevant to a question. While the schema is small this is the whole text describe_schema returns (strategy \"full\", in `schema`, and the filters are ignored). For a large schema it is the models, columns and relationships that share the most words with the question (strategy \"search\", in `results`), which `item_type` and `model_name` narrow.",
            "annotations": annotations("Get Context"),
            "inputSchema": object_schema(
                json!({
                    "question": question_schema("The question to find schema for, in the user's own words."),
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_SEARCH_LIMIT,
                        "default": DEFAULT_CONTEXT_LIMIT,
                        "description": "The most search results to return."
                    },
                    "item_type": {
                        "type": "string",
                        "enum": item_types,
                        "description": "Only search results of this kind."
                    },
                    "model_name": {
                        "type": "string",
                        "description": "Only search results that belong to this model (a table name)."
                    }
                }),
                &["question"],
            ),
            "outputSchema": object_schema(
                json!({
                    "strategy": { "type": "string", "enum": ["full", "search"] },
                    "schema": { "type": "string" },
                    "results": {
                        "type": "array",
                        "items": object_schema(
                            json!({
                                "text": { "type": "string" },
                                "item_type": { "type": "string", "enum": item_types },
                                "model_name": { "type": "string" },
                                "item_name": { "type": "string" },
                                "data_type": { "type": "string" },
                                "expression": { "type": "string" },
                                "is_calculated": { "type": "boolean" }
                            }),
                            &[
                                "text",
                                "item_type",
                                "model_name",
                                "item_name",
                                "data_type",
                                "expression",
                                "is_calculated",
                            ],
                        )
                    }
                }),
                &["strategy"],
            )
        }),
    ];
    debug_assert!(
        defs.iter()
            .map(|def| def["name"].as_str())
            .eq(CONTEXT_TOOL_NAMES.iter().copied().map(Some)),
        "the context tools are listed in the order the loader reserves their names in"
    );
    defs
}

/// One worked example as the tools return it, built once when the engine
/// compiles its state: what a question is matched against to find it, and the
/// row both tools say of it. A call serialises nothing of an example again.
#[derive(Debug)]
pub(crate) struct StoredExample {
    /// The example's question: what equal scores are ordered by.
    question: String,
    document: Document,
    /// The question, the call that answers it, its tags joined by commas, its
    /// notes when it has any, and where it came from: its `source` and `path`.
    row: JsonMap<String, Json>,
    /// The file's `source`, or `user` when it names none.
    source: String,
    /// Where the example lives in the deployment's metadata directory. The
    /// path it was loaded from on this machine is nobody's business.
    path: String,
}

impl StoredExample {
    pub(super) fn new(example: &KnowledgeExample) -> Self {
        let stem = example.id.strip_prefix("example:").unwrap_or(&example.id);
        let source = example
            .source
            .clone()
            .unwrap_or_else(|| DEFAULT_SOURCE.to_string());
        let path = format!("knowledge/examples/{stem}.md");
        // The body of the file is notes for the agent. An example without
        // any has no `notes`, rather than an empty one.
        let notes = (!example.notes.is_empty()).then_some(example.notes.as_str());
        Self {
            question: example.question.clone(),
            document: Document::of_example(example),
            row: pair_row(
                &example.question,
                &example.tool,
                &example.arguments,
                &example.tags,
                notes,
                &source,
                &path,
            ),
            source,
            path,
        }
    }
}

/// The row both tools say of a pair, whoever wrote it.
fn pair_row(
    question: &str,
    tool: &str,
    arguments: &JsonMap<String, Json>,
    tags: &[String],
    notes: Option<&str>,
    source: &str,
    path: &str,
) -> JsonMap<String, Json> {
    let mut row = JsonMap::new();
    row.insert("nl_query".to_string(), json!(question));
    row.insert("tool".to_string(), json!(tool));
    row.insert("arguments".to_string(), Json::Object(arguments.clone()));
    row.insert("tags".to_string(), json!(tags.join(",")));
    if let Some(notes) = notes {
        row.insert("notes".to_string(), json!(notes));
    }
    row.insert("source".to_string(), json!(source));
    row.insert("path".to_string(), json!(path));
    row
}

/// One pair the caller's own agent stored, as the tools return it: read for
/// this call, and already proven to be a call the caller's role could make
/// now ([`super::memory`]). Its source is `agent`, which no knowledge file
/// may claim, and its path is its handle — there is no file behind it.
#[derive(Debug)]
pub(super) struct StoredPair {
    question: String,
    document: Document,
    row: JsonMap<String, Json>,
    path: String,
}

impl StoredPair {
    pub(super) fn new(
        path: String,
        question: String,
        tool: &str,
        arguments: &JsonMap<String, Json>,
        tags: &[String],
    ) -> Self {
        Self {
            document: Document::of_call(&question, tool, arguments),
            row: pair_row(&question, tool, arguments, tags, None, AGENT_SOURCE, &path),
            question,
            path,
        }
    }
}

/// Something `recall_queries` may return: an example an analyst wrote, or a
/// pair the caller's agent stored. Both are matched by the same words.
#[derive(Clone, Copy)]
enum Candidate<'a> {
    Written(&'a StoredExample),
    Stored(&'a StoredPair),
}

impl<'a> Candidate<'a> {
    fn document(self) -> &'a Document {
        match self {
            Self::Written(example) => &example.document,
            Self::Stored(pair) => &pair.document,
        }
    }

    /// What equal scores are ordered by: a hand-written example before a
    /// stored pair, then the question, then the path.
    fn order(self) -> (bool, &'a str, &'a str) {
        match self {
            Self::Written(example) => (false, &example.question, &example.path),
            Self::Stored(pair) => (true, &pair.question, &pair.path),
        }
    }

    /// The candidate as `recall_queries` returns it.
    fn recalled(self, score: usize) -> Json {
        let mut row = match self {
            Self::Written(example) => example.row.clone(),
            Self::Stored(pair) => pair.row.clone(),
        };
        row.insert("score".to_string(), json!(score));
        Json::Object(row)
    }
}

/// Answer a call to one of the five tools, or nothing when `name` is not one
/// of them — or when the deployment has no `context:` section, in which case
/// the names are nobody's and the call is an unknown tool like any other.
///
/// A role the section does not admit is told what a business tool hidden from
/// it says, and nothing about what the tool would have answered: the role is
/// looked at before the arguments are.
pub(crate) fn call(
    catalog: &ContextCatalog,
    role: &str,
    name: &str,
    params: &Json,
) -> Option<Json> {
    if !CONTEXT_TOOL_NAMES.contains(&name) || !catalog.is_published() {
        return None;
    }
    let Some(view) = catalog.view(role) else {
        return Some(tool_err("tool is not available for this role", None));
    };
    Some(match answer(catalog, view, name, params) {
        Ok(result) => tool_result(result),
        Err(message) => tool_err(message, None),
    })
}

/// A result as it is sent: the object as `structuredContent`, and the same
/// object as compact JSON in `content`.
fn envelope(result: Json) -> Json {
    let text = serde_json::to_string(&result).unwrap_or_default();
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": result,
        "isError": false,
    })
}

/// How many bytes a result is once it is sent. It ships twice — as an object,
/// and again as a string in which every quote and line break of the first
/// copy is escaped — so this is more than twice the size of the object, and
/// it is what the result ceiling is held against.
pub(super) fn sent_bytes(result: Json) -> usize {
    json_encoded_len(&envelope(result))
}

/// A successful result, or a refusal when both copies of it together are
/// over the ceiling every tool result is under.
pub(crate) fn tool_result(result: Json) -> Json {
    let envelope = envelope(result);
    if json_encoded_len(&envelope) > MCP_MAX_TOOL_RESULT_BYTES {
        return tool_err(
            format!("tool result omitted because it exceeded {MCP_MAX_TOOL_RESULT_BYTES} bytes"),
            None,
        );
    }
    envelope
}

/// What `get_instructions` answers a role.
pub(super) fn instructions_result(view: &RoleView) -> Json {
    json!({ "instructions": view.instructions })
}

/// What `describe_schema` answers a role.
pub(super) fn schema_result(view: &RoleView) -> Json {
    json!({ "schema": view.schema_text })
}

/// What `list_stored_queries` answers a caller: every example in its role's
/// view, in id order, then `stored` — the pairs the caller's own agent
/// stored — in the order given, which is the most recently stored first; or
/// those of one source; cut to `limit`.
pub(super) fn stored_queries_result(
    examples: &[StoredExample],
    view: &RoleView,
    stored: &[StoredPair],
    source: Option<&str>,
    limit: usize,
) -> Json {
    let written = view
        .examples
        .iter()
        .filter_map(|index| examples.get(*index))
        .filter(|example| source.is_none_or(|wanted| example.source == wanted))
        .map(|example| &example.row);
    let stored = stored
        .iter()
        .filter(|_| source.is_none_or(|wanted| wanted == AGENT_SOURCE))
        .map(|pair| &pair.row);
    let queries: Vec<Json> = written
        .chain(stored)
        .take(limit)
        .map(|row| Json::Object(row.clone()))
        .collect();
    json!({ "queries": queries })
}

/// What `recall_queries` answers a caller: the examples in its role's view
/// and the pairs its own agent stored, ranked together by the words they
/// share with the question, the best `limit` of them.
pub(super) fn recall_result(
    examples: &[StoredExample],
    view: &RoleView,
    stored: &[StoredPair],
    asked: &Recall,
) -> Json {
    let question = Question::new(&asked.question);
    let written = view
        .examples
        .iter()
        .filter_map(|index| examples.get(*index))
        .map(Candidate::Written);
    let scored = written
        .chain(stored.iter().map(Candidate::Stored))
        .map(|candidate| (question.score(candidate.document()), candidate));
    let matches: Vec<Json> = search::rank(scored, asked.limit, |candidate| candidate.order())
        .into_iter()
        .map(|(score, candidate)| candidate.recalled(score))
        .collect();
    json!({ "matches": matches })
}

/// What a `recall_queries` call asks for, once its arguments are accepted.
pub(super) struct Recall {
    question: String,
    limit: usize,
}

impl Recall {
    pub(super) fn parse(params: &Json) -> Result<Self, String> {
        let args = tool_arguments(params, &["question", "limit"])?;
        Ok(Self {
            question: question_arg(&args)?.to_string(),
            limit: limit_arg(&args, MAX_SEARCH_LIMIT)?.unwrap_or(DEFAULT_RECALL_LIMIT),
        })
    }
}

/// What a `list_stored_queries` call asks for, once its arguments are
/// accepted.
pub(super) struct Listing {
    source: Option<String>,
    limit: usize,
}

impl Listing {
    pub(super) fn parse(params: &Json) -> Result<Self, String> {
        let args = tool_arguments(params, &["source", "limit"])?;
        Ok(Self {
            // An empty source is no filter, as an absent one is.
            source: optional_string_arg(&args, "source")?
                .filter(|source| !source.is_empty())
                .map(str::to_string),
            limit: limit_arg(&args, MAX_LIST_LIMIT)?.unwrap_or(usize::MAX),
        })
    }

    /// Whether the list could hold a pair an agent stored: it is not narrowed
    /// to a source only a knowledge file has.
    pub(super) fn wants_stored(&self) -> bool {
        self.source
            .as_deref()
            .is_none_or(|wanted| wanted == AGENT_SOURCE)
    }

    pub(super) fn result(
        &self,
        examples: &[StoredExample],
        view: &RoleView,
        stored: &[StoredPair],
    ) -> Json {
        stored_queries_result(examples, view, stored, self.source.as_deref(), self.limit)
    }
}

fn answer(
    catalog: &ContextCatalog,
    view: &RoleView,
    name: &str,
    params: &Json,
) -> Result<Json, String> {
    match name {
        "get_instructions" => {
            tool_arguments(params, &[])?;
            Ok(instructions_result(view))
        }
        // For a role whose agent stores, these two are answered where the
        // stored pairs are read ([`super::memory`]); here nothing is stored.
        RECALL_QUERIES => Ok(recall_result(
            &catalog.examples,
            view,
            &[],
            &Recall::parse(params)?,
        )),
        LIST_STORED_QUERIES => Ok(Listing::parse(params)?.result(&catalog.examples, view, &[])),
        "describe_schema" => {
            tool_arguments(params, &[])?;
            Ok(schema_result(view))
        }
        "get_context" => {
            let args = tool_arguments(params, &["question", "limit", "item_type", "model_name"])?;
            let question = question_arg(&args)?;
            let limit = limit_arg(&args, MAX_SEARCH_LIMIT)?.unwrap_or(DEFAULT_CONTEXT_LIMIT);
            // A kind the deployment has no item of is not one to narrow by:
            // without the metric tools there is no cube to find.
            let kinds = catalog.item_types();
            let item_type = match args.get("item_type").filter(|value| !value.is_null()) {
                None => None,
                Some(value) => Some(
                    value
                        .as_str()
                        .filter(|name| kinds.contains(name))
                        .and_then(ItemType::parse)
                        .ok_or_else(|| format!("item_type must be one of {}", kinds.join(", ")))?,
                ),
            };
            let model_name = optional_string_arg(&args, "model_name")?;
            Ok(
                match schema_text::get_context(
                    &view.schema_text,
                    view.schema_whole,
                    &view.schema_items,
                    question,
                    limit,
                    item_type,
                    model_name,
                ) {
                    Context::Full(schema) => json!({ "strategy": "full", "schema": schema }),
                    Context::Search(results) => json!({
                        "strategy": "search",
                        "results": results.into_iter().map(item_row).collect::<Vec<_>>()
                    }),
                },
            )
        }
        // `call` lets through only the five names above.
        _ => Err("unknown tool".to_string()),
    }
}

/// The `question` of a search: a string of 1 to 512 bytes once trimmed.
fn question_arg(args: &Json) -> Result<&str, String> {
    let question = args
        .get("question")
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|question| !question.is_empty())
        .ok_or("question must be a non-empty string")?;
    if question.len() > MAX_QUESTION_BYTES {
        return Err(format!(
            "question must be at most {MAX_QUESTION_BYTES} bytes"
        ));
    }
    Ok(question)
}

/// The `limit` of a call, when it gave one: an integer from 1 to `max`.
fn limit_arg(args: &Json, max: usize) -> Result<Option<usize>, String> {
    let Some(value) = args.get("limit").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    value
        .as_u64()
        .and_then(|limit| usize::try_from(limit).ok())
        .filter(|limit| (1..=max).contains(limit))
        .map(Some)
        .ok_or_else(|| format!("limit must be between 1 and {max}"))
}

/// An argument that is a string when it is given at all.
fn optional_string_arg<'a>(args: &'a Json, name: &str) -> Result<Option<&'a str>, String> {
    match args.get(name).filter(|value| !value.is_null()) {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .map(Some)
            .ok_or_else(|| format!("{name} must be a string")),
    }
}

fn item_row(item: &SchemaItem) -> Json {
    json!({
        "text": item.text,
        "item_type": item.item_type.as_str(),
        "model_name": item.model_name,
        "item_name": item.item_name,
        "data_type": item.data_type,
        "expression": item.expression,
        "is_calculated": item.is_calculated,
    })
}

#[cfg(test)]
mod tests {
    use donat_metadata::knowledge::{
        MAX_CONTEXT_INSTRUCTIONS_BYTES, MAX_CONTEXT_INSTRUCTIONS_WITH_METRICS_BYTES,
    };

    use super::*;

    #[test]
    fn the_five_tools_are_defined_in_the_order_their_names_are_reserved_in() {
        let defs = tool_defs(false, false);
        let names: Vec<&str> = defs
            .iter()
            .map(|def| def["name"].as_str().expect("a tool has a name"))
            .collect();
        assert_eq!(names, CONTEXT_TOOL_NAMES);
        for def in &defs {
            // Every one is read-only and says so in full.
            assert_eq!(
                def["annotations"],
                json!({
                    "title": def["annotations"]["title"],
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                }),
                "{def}"
            );
            // None takes an argument it does not declare.
            assert_eq!(def["inputSchema"]["additionalProperties"], json!(false));
            assert_eq!(def["outputSchema"]["type"], json!("object"));
        }
    }

    #[test]
    fn the_kinds_get_context_lists_are_the_ones_the_deployment_has() {
        let kinds = |cubes: bool| {
            let defs = tool_defs(cubes, false);
            let get_context = defs
                .iter()
                .find(|def| def["name"] == json!("get_context"))
                .expect("get_context is defined")
                .clone();
            let input = get_context["inputSchema"]["properties"]["item_type"]["enum"].clone();
            let output = get_context["outputSchema"]["properties"]["results"]["items"]
                ["properties"]["item_type"]["enum"]
                .clone();
            // A result is of a kind a call may ask for.
            assert_eq!(input, output);
            input
        };
        // Without the metric tools a deployment has no cube to find, and the
        // definition is the one it always had.
        assert_eq!(kinds(false), json!(["model", "column", "relationship"]));
        assert_eq!(
            kinds(true),
            json!([
                "model",
                "column",
                "relationship",
                "cube",
                "measure",
                "cube_dimension",
                "time_dimension"
            ])
        );
        // Nothing else in the five definitions depends on it.
        let mut with = tool_defs(true, false);
        let without = tool_defs(false, false);
        with[4] = without[4].clone();
        assert_eq!(with, without);
    }

    #[test]
    fn the_metric_tools_and_a_storing_role_change_different_definitions() {
        // Whether the deployment publishes the metric tools decides what
        // `get_context` lists; whether the role's agent stores decides what
        // `recall_queries` and `list_stored_queries` say of the source
        // `agent`. Neither reaches the other's definitions, in any of the
        // four combinations.
        let by_name = |defs: Vec<Json>| -> std::collections::BTreeMap<String, Json> {
            defs.into_iter()
                .map(|def| (def["name"].as_str().expect("a name").to_string(), def))
                .collect()
        };
        for stores in [false, true] {
            let (with, without) = (
                by_name(tool_defs(true, stores)),
                by_name(tool_defs(false, stores)),
            );
            for name in CONTEXT_TOOL_NAMES {
                assert_eq!(with[name] == without[name], name != "get_context", "{name}");
            }
        }
        for cubes in [false, true] {
            let (storing, plain) = (
                by_name(tool_defs(cubes, true)),
                by_name(tool_defs(cubes, false)),
            );
            for name in CONTEXT_TOOL_NAMES {
                let told_of_agent = name == RECALL_QUERIES || name == LIST_STORED_QUERIES;
                assert_eq!(storing[name] == plain[name], !told_of_agent, "{name}");
            }
            // The kinds a storing role may narrow by are the deployment's.
            assert_eq!(
                storing["get_context"]["inputSchema"]["properties"]["item_type"]["enum"],
                json!(ItemType::names(cubes))
            );
        }
    }

    #[test]
    fn initialize_instructions_are_the_workflow_then_the_deployments_own() {
        let context = |instructions: Option<&str>| McpContext {
            permissions: vec!["user".to_string()],
            instructions: instructions.map(str::to_string),
            store_query: None,
            unanswered: None,
            data: true,
        };
        assert_eq!(initialize_instructions(&context(None), false), WORKFLOW);
        assert_eq!(initialize_instructions(&context(Some("")), false), WORKFLOW);
        assert_eq!(
            initialize_instructions(&context(Some("Pets are identified by id.")), false),
            format!("{WORKFLOW}\n\nPets are identified by id.")
        );
        // Every context tool is named in the workflow.
        for name in CONTEXT_TOOL_NAMES {
            assert!(WORKFLOW.contains(&format!("`{name}`")), "{name}");
        }
    }

    #[test]
    fn initialize_instructions_fit_in_2000_bytes() {
        // The loader bounds what a deployment may add; the engine's own text
        // and the blank line between them must leave room for all of it.
        let longest = "x".repeat(MAX_CONTEXT_INSTRUCTIONS_BYTES);
        let context = McpContext {
            permissions: vec!["user".to_string()],
            instructions: Some(longest),
            store_query: None,
            unanswered: None,
            data: true,
        };
        let bytes = initialize_instructions(&context, false).len();
        assert!(bytes <= 2_000, "initialize.instructions is {bytes} bytes");
        assert!(
            WORKFLOW.len() <= 498,
            "the workflow is {} bytes",
            WORKFLOW.len()
        );
    }

    #[test]
    fn the_metric_step_is_the_fifth_and_comes_before_the_deployments_own_text() {
        let context = |instructions: Option<&str>| McpContext {
            permissions: vec!["user".to_string()],
            instructions: instructions.map(str::to_string),
            store_query: None,
            unanswered: None,
            data: true,
        };
        let step = "5. For named metrics, call `list_cubes` and `describe_cube`, then `query_cube`, instead of fetching rows and adding them up.";
        assert_eq!(
            initialize_instructions(&context(None), true),
            format!("{WORKFLOW}\n{step}")
        );
        assert_eq!(
            initialize_instructions(&context(Some("Pets are identified by id.")), true),
            format!("{WORKFLOW}\n{step}\n\nPets are identified by id.")
        );
        // The step is 125 bytes with its line break. Beside `metrics:` the
        // loader holds a deployment's own text to less, so the longest it
        // allows still leaves the whole within 2,000 bytes.
        let longest = "x".repeat(MAX_CONTEXT_INSTRUCTIONS_WITH_METRICS_BYTES);
        let bytes = initialize_instructions(&context(Some(&longest)), true).len();
        assert_eq!(
            bytes,
            WORKFLOW.len() + 125 + 2 + MAX_CONTEXT_INSTRUCTIONS_WITH_METRICS_BYTES
        );
        assert!(bytes <= 2_000, "initialize.instructions is {bytes} bytes");
    }

    #[test]
    fn a_storing_role_adds_nothing_to_initialize_beside_the_metric_step() {
        // `context.store_query` gives a role one more tool and the
        // `initialize` text nothing: with it, beside `metrics:` and with the
        // longest text the loader allows there, the whole is what it is
        // without it, and within 2,000 bytes.
        let longest = "x".repeat(MAX_CONTEXT_INSTRUCTIONS_WITH_METRICS_BYTES);
        let context = |store_query: Option<donat_metadata::McpStoreQuery>| McpContext {
            permissions: vec!["user".to_string()],
            instructions: Some(longest.clone()),
            store_query,
            unanswered: None,
            data: true,
        };
        let storing = serde_json::from_value(json!({ "permissions": ["user"] }))
            .expect("store_query deserializes");
        let with = initialize_instructions(&context(Some(storing)), true);
        assert_eq!(with, initialize_instructions(&context(None), true));
        assert!(!with.contains("store_query"), "{with}");
        assert!(
            with.len() <= 2_000,
            "initialize.instructions is {} bytes",
            with.len()
        );
    }

    #[test]
    fn a_result_is_its_own_json_in_content() {
        let result = json!({ "schema": "### Model: pet\n", "n": [1, 2] });
        let envelope = tool_result(result.clone());
        assert_eq!(envelope["isError"], json!(false));
        assert_eq!(envelope["structuredContent"], result);
        let text = envelope["content"][0]["text"].as_str().expect("text");
        assert!(!text.contains('\n'), "the text is compact: {text}");
        assert_eq!(serde_json::from_str::<Json>(text).expect("JSON"), result);
        assert_eq!(envelope["content"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn a_result_over_the_ceiling_is_refused_whole() {
        let envelope = tool_result(json!({ "schema": "x".repeat(MCP_MAX_TOOL_RESULT_BYTES) }));
        assert_eq!(envelope["isError"], json!(true));
        assert!(envelope.get("structuredContent").is_none());
        assert_eq!(
            envelope["content"][0]["text"],
            json!("tool result omitted because it exceeded 1048576 bytes")
        );

        // The ceiling is on what is sent: the object, and the object again as
        // a string. `{"schema":"…"}` around n letters is 2n + 106 bytes sent,
        // so the largest text that fits is 524,235 letters — not 1,048,563.
        let sent = |letters: usize| sent_bytes(json!({ "schema": "x".repeat(letters) }));
        assert_eq!(sent(0), 106);
        assert_eq!(sent(524_235), MCP_MAX_TOOL_RESULT_BYTES);
        let fits = tool_result(json!({ "schema": "x".repeat(524_235) }));
        assert_eq!(fits["isError"], json!(false));
        let over = tool_result(json!({ "schema": "x".repeat(524_236) }));
        assert_eq!(over["isError"], json!(true));
        // A line break is one byte of the text, two in the object and three
        // in the string; a quote is one, two and four.
        assert_eq!(sent_bytes(json!({ "schema": "\n" })), 106 + 5);
        assert_eq!(sent_bytes(json!({ "schema": "\"" })), 106 + 6);
        assert_eq!(sent_bytes(json!({ "schema": "é" })), 106 + 4);
    }

    #[test]
    fn limit_is_an_integer_in_range_or_absent() {
        assert_eq!(limit_arg(&json!({}), 20), Ok(None));
        assert_eq!(limit_arg(&json!({ "limit": null }), 20), Ok(None));
        assert_eq!(limit_arg(&json!({ "limit": 1 }), 20), Ok(Some(1)));
        assert_eq!(limit_arg(&json!({ "limit": 20 }), 20), Ok(Some(20)));
        for bad in [
            json!(0),
            json!(21),
            json!(-1),
            json!(1.5),
            json!("3"),
            json!([3]),
        ] {
            assert_eq!(
                limit_arg(&json!({ "limit": bad }), 20),
                Err("limit must be between 1 and 20".to_string()),
                "{bad}"
            );
        }
        assert_eq!(
            limit_arg(&json!({ "limit": 1001 }), 1000),
            Err("limit must be between 1 and 1000".to_string())
        );
    }

    #[test]
    fn question_is_trimmed_and_bounded_in_bytes() {
        assert_eq!(question_arg(&json!({ "question": "  pets  " })), Ok("pets"));
        for bad in [
            json!({}),
            json!({ "question": "" }),
            json!({ "question": " \n" }),
            json!({ "question": 1 }),
        ] {
            assert_eq!(
                question_arg(&bad),
                Err("question must be a non-empty string".to_string()),
                "{bad}"
            );
        }
        let longest = "x".repeat(MAX_QUESTION_BYTES);
        assert_eq!(
            question_arg(&json!({ "question": longest })),
            Ok(longest.as_str())
        );
        // 256 two-byte letters are the 512 bytes allowed: the bound is not
        // on characters, of which there are half as many.
        let widest = "é".repeat(256);
        assert_eq!(
            question_arg(&json!({ "question": widest })),
            Ok(widest.as_str())
        );
        // 257 two-byte letters are 514 bytes.
        assert_eq!(
            question_arg(&json!({ "question": "é".repeat(257) })),
            Err("question must be at most 512 bytes".to_string())
        );
    }
}
