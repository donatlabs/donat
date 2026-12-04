//! Business knowledge declared beside the metadata.
//!
//! ```text
//! metadata/
//! └─ knowledge/
//!    ├─ rules/<id>.md       # one prose rule per file
//!    ├─ examples/<id>.md    # one worked example per file
//!    └─ knowledge_test.yaml # the tests beside them, read by `donat test`
//! ```
//!
//! A rule is a sentence an agent should know and the prose that explains it. An
//! example pairs a question with the published tool call that answers it. Each
//! is one Markdown file that opens with a YAML block between two `---` lines,
//! and each names the roles that may read it. The file name is the id.
//!
//! This module decides only what the files alone can decide: that every file
//! under `knowledge/` is one the engine reads, that it parses, that it is
//! within its bounds, and that it holds no character a reviewer cannot see. A file that fails is a load error that names it — never a
//! file skipped, because a skipped file is one somebody believes is served.
//! Whether a role, a tool or a table a file names exists is decided once, over
//! the composed metadata, by `validate_knowledge_references`: any of them may
//! be declared by a base. What only a database can say — whether a column
//! exists, and what a role can reach through the tools published to it — is
//! left to the engine.
//!
//! Every size bound is in UTF-8 bytes.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::loader::LoadError;
use crate::types::Metadata;

/// At most this many rule files, and this many example files.
pub const MAX_KNOWLEDGE_FILES: usize = 1_000;
/// Every rule and example file of a deployment together.
pub const MAX_KNOWLEDGE_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_RULE_BODY_BYTES: usize = 16_384;
pub const MAX_EXAMPLE_BODY_BYTES: usize = 4_096;
pub const MAX_DESCRIPTION_BYTES: usize = 256;
pub const MAX_QUESTION_BYTES: usize = 512;
pub const MAX_SOURCE_BYTES: usize = 128;
/// An example's `arguments`, encoded as JSON.
pub const MAX_ARGUMENTS_BYTES: usize = 4_096;
pub const MAX_TAGS: usize = 16;
/// A tag is counted in characters, not bytes: it is a word, not a size.
pub const MAX_TAG_CHARS: usize = 32;
/// `context.instructions` in `mcp.yaml`.
pub const MAX_CONTEXT_INSTRUCTIONS_BYTES: usize = 1_500;
/// `context.instructions` in an `mcp.yaml` that also has a `metrics:` section:
/// the engine's workflow gains a step about the metric tools, and the whole of
/// `initialize.instructions` stays within 2,000 bytes.
pub const MAX_CONTEXT_INSTRUCTIONS_WITH_METRICS_BYTES: usize = 1_400;

/// The tools the engine serves knowledge and the schema description through,
/// in the order they are listed. A deployment publishes all of them with
/// `context:` in `mcp.yaml`, and may not give one of its own tools any of
/// these names.
pub const CONTEXT_TOOL_NAMES: [&str; 5] = [
    "get_instructions",
    "recall_queries",
    "list_stored_queries",
    "describe_schema",
    "get_context",
];

/// The one context tool that writes: it stores a question with the published
/// tool call that answered it. Published by `context.store_query`, to the
/// roles that block names. Reserved like the five above, and kept out of
/// their list, whose length and order are how the read tools are listed.
pub const STORE_QUERY_TOOL: &str = "store_query";
/// How many days an agent's memory is kept when
/// `context.store_query.retention_days` does not say.
pub const DEFAULT_MEMORY_RETENTION_DAYS: u32 = 90;
/// The most days `context.store_query.retention_days` may say: ten years.
pub const MAX_MEMORY_RETENTION_DAYS: u32 = 3_650;
/// The source every pair an agent stored is served under. No knowledge file
/// may claim it: the label is how a reader tells what a person wrote from what
/// an agent did.
pub const AGENT_SOURCE: &str = "agent";
/// The source `donat memory dump` gives every example file it writes. It is a
/// marker, not a label: a file that still carries it is an agent's call nobody
/// has read, and it does not load. The person who reviews the file replaces it
/// with a source of their own, and that edit is the review.
pub const DUMPED_SOURCE: &str = "stored query";
/// The schema and the name of the table stored pairs are kept in. The engine's
/// migrations create it, the engine alone reads and writes it, and no
/// deployment may track it.
pub const STORE_TABLE_SCHEMA: &str = "donat";
pub const STORE_TABLE_NAME: &str = "stored_query";
/// The session variable that names the person a stored pair belongs to, unless
/// `context.store_query.subject` names another.
pub const DEFAULT_STORE_SUBJECT: &str = "X-Donat-User-Id";
/// The source that holds stored pairs when neither `context.store_query.source`
/// nor a tenancy declaration names one.
pub const DEFAULT_STORE_SOURCE: &str = "default";

const RULES_DIR: &str = "rules";
const EXAMPLES_DIR: &str = "examples";
const SKILLS_DIR: &str = "skills";
const TEST_FILE_SUFFIX: &str = "_test.yaml";
const FILE_SUFFIX: &str = ".md";

const FRONT_MATTER_FENCE: &str = "---";
const MISSING_FRONT_MATTER: &str = "front matter is missing: the file must open with a '---' line";
const UNCLOSED_FRONT_MATTER: &str = "front matter is not closed by a '---' line";
const UNEXPECTED_FILE: &str = "unexpected file: only rules/*.md, examples/*.md, skills/<name>/… and *_test.yaml belong under knowledge/";
const BAD_FILE_NAME: &str = "file name must be [a-z0-9][a-z0-9_-]{0,63} followed by .md";

/// What a deployment declared for its agents to know.
///
/// Loaded from the `knowledge/` directory of a metadata directory and of every
/// base it extends. It is not part of the serialized metadata document.
#[derive(Debug, Clone, Default)]
pub struct Knowledge {
    /// Every `knowledge/` directory that was present, bases first. A directory
    /// that holds no rule and no example yet is still a declaration, and still
    /// needs something to serve it.
    pub directories: Vec<PathBuf>,
    /// Ordered by id.
    pub rules: Vec<KnowledgeRule>,
    /// Ordered by id.
    pub examples: Vec<KnowledgeExample>,
    /// Playbooks, one directory each under `knowledge/skills/`, ordered by
    /// name (spec 016).
    pub skills: Vec<crate::skills::KnowledgeSkill>,
    /// The size of every rule and example file together.
    pub bytes: u64,
}

/// One prose rule: `knowledge/rules/<stem>.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeRule {
    /// `rule:<stem>`.
    pub id: String,
    /// The file it was read from, for messages.
    pub path: PathBuf,
    /// One line: what search shows and what a schema description names.
    pub description: String,
    /// The roles that may read the rule. Never empty.
    pub roles: Vec<String>,
    pub applies_to: KnowledgeAppliesTo,
    /// The rule itself, in Markdown, with `\n` line endings.
    pub body: String,
}

/// What a rule is about. Every entry narrows who the rule is served to: a role
/// that cannot reach one of them is not served the rule.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnowledgeAppliesTo {
    /// Names of tools published in `mcp.yaml`.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Table names as an agent sees them.
    #[serde(default)]
    pub tables: Vec<String>,
    /// `<table>.<column>`.
    #[serde(default)]
    pub columns: Vec<String>,
}

/// One worked example: `knowledge/examples/<stem>.md`. A question in the
/// user's own words and the published tool call that answers it.
#[derive(Debug, Clone, PartialEq)]
pub struct KnowledgeExample {
    /// `example:<stem>`.
    pub id: String,
    /// The file it was read from, for messages.
    pub path: PathBuf,
    pub question: String,
    /// A tool published in `mcp.yaml`.
    pub tool: String,
    /// The arguments of the call. May be empty.
    pub arguments: serde_json::Map<String, serde_json::Value>,
    /// The roles that may read the example. Never empty.
    pub roles: Vec<String>,
    /// Returned with the example, joined by commas.
    pub tags: Vec<String>,
    /// Who wrote the example, or where it came from.
    pub source: Option<String>,
    /// The file's body: notes for the agent, returned with the example to
    /// every role it names. May be empty.
    pub notes: String,
}

impl Knowledge {
    /// Whether any composed directory has a `knowledge/` directory, with or
    /// without files in it.
    pub fn is_declared(&self) -> bool {
        !self.directories.is_empty()
    }

    /// Put a base directory's knowledge under this one's.
    ///
    /// A union and nothing else. An id declared on both sides stays twice in
    /// the list, base first, and is refused by [`validate_knowledge`] — where
    /// the refusal can name both files.
    pub(crate) fn merge_base(&mut self, base: Knowledge) {
        let Knowledge {
            mut directories,
            mut rules,
            mut examples,
            mut skills,
            bytes,
        } = base;
        directories.append(&mut self.directories);
        self.directories = directories;
        rules.append(&mut self.rules);
        rules.sort_by(|a, b| a.id.cmp(&b.id));
        self.rules = rules;
        examples.append(&mut self.examples);
        examples.sort_by(|a, b| a.id.cmp(&b.id));
        self.examples = examples;
        skills.append(&mut self.skills);
        skills.sort_by(|a, b| a.name.cmp(&b.name));
        self.skills = skills;
        self.bytes += bytes;
    }
}

/// Read `<metadata_dir>/knowledge`, or declare nothing when it is absent.
///
/// Files are read in name order, each to completion or to the first problem,
/// which is returned naming the file.
pub(crate) fn load_knowledge(metadata_dir: &Path) -> Result<Knowledge, LoadError> {
    let root = metadata_dir.join("knowledge");
    if !root.exists() {
        return Ok(Knowledge::default());
    }
    if !root.is_dir() {
        return Err(refused(&root, UNEXPECTED_FILE));
    }

    let mut rule_files = Vec::new();
    let mut example_files = Vec::new();
    let mut skills = Vec::new();
    for path in sorted_entries(&root)? {
        let name = file_name(&path);
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            match name.as_str() {
                RULES_DIR => rule_files = knowledge_files(&path)?,
                EXAMPLES_DIR => example_files = knowledge_files(&path)?,
                SKILLS_DIR => skills = crate::skills::load_skills(&path)?,
                _ => return Err(refused(&first_file_in(&path)?, UNEXPECTED_FILE)),
            }
        } else if !name.ends_with(TEST_FILE_SUFFIX) {
            return Err(refused(&path, UNEXPECTED_FILE));
        }
    }

    // Sizes are taken from the directory before a byte of any file is read, so
    // a directory over the ceiling costs a listing and nothing more.
    let mut bytes = 0u64;
    for (_, path) in rule_files.iter().chain(&example_files) {
        let size = std::fs::metadata(path)
            .map_err(|source| LoadError::Io {
                path: path.clone(),
                source,
            })?
            .len();
        bytes = bytes.saturating_add(size);
    }
    check_totals(&root, rule_files.len(), example_files.len(), bytes)?;

    let mut rules = Vec::with_capacity(rule_files.len());
    for (stem, path) in rule_files {
        let text = read(&path)?;
        let rule = parse_rule(format!("rule:{stem}"), &path, &text)
            .map_err(|message| LoadError::Knowledge { path, message })?;
        rules.push(rule);
    }
    let mut examples = Vec::with_capacity(example_files.len());
    for (stem, path) in example_files {
        let text = read(&path)?;
        let example = parse_example(format!("example:{stem}"), &path, &text)
            .map_err(|message| LoadError::Knowledge { path, message })?;
        examples.push(example);
    }
    rules.sort_by(|a, b| a.id.cmp(&b.id));
    examples.sort_by(|a, b| a.id.cmp(&b.id));

    Ok(Knowledge {
        directories: vec![root],
        rules,
        examples,
        skills,
        bytes,
    })
}

/// What is decided once, over the composition that will be served.
///
/// A `knowledge/` directory in an overlay may be served by a `context:` its
/// base declared, and an id may be declared once in each, so neither can be
/// judged while one directory is being read.
pub(crate) fn validate_knowledge(metadata: &Metadata) -> Result<(), LoadError> {
    let knowledge = &metadata.knowledge;
    let Some(root) = knowledge.directories.last() else {
        return Ok(());
    };
    if metadata.mcp.context.is_none() {
        return Err(refused(
            root,
            "knowledge/ is declared but mcp.yaml has no context section, so nothing would ever serve it",
        ));
    }
    let twice = |id: &str, first: &Path, second: &Path| LoadError::Knowledge {
        path: second.to_path_buf(),
        message: format!(
            "id `{id}` is declared twice: {} and {}",
            first.display(),
            second.display()
        ),
    };
    if let Some(pair) = knowledge
        .rules
        .windows(2)
        .find(|pair| pair[0].id == pair[1].id)
    {
        return Err(twice(&pair[0].id, &pair[0].path, &pair[1].path));
    }
    if let Some(pair) = knowledge
        .examples
        .windows(2)
        .find(|pair| pair[0].id == pair[1].id)
    {
        return Err(twice(&pair[0].id, &pair[0].path, &pair[1].path));
    }
    if let Some(pair) = knowledge
        .skills
        .windows(2)
        .find(|pair| pair[0].name == pair[1].name)
    {
        return Err(LoadError::Knowledge {
            path: pair[1].path.clone(),
            message: format!(
                "skill `{}` is declared twice: {} and {}",
                pair[0].name,
                pair[0].path.display(),
                pair[1].path.display()
            ),
        });
    }
    check_totals(
        root,
        knowledge.rules.len(),
        knowledge.examples.len(),
        knowledge.bytes,
    )
}

/// What a knowledge file names, checked against the composition that will
/// serve it: its roles, the tool an example calls, and what a rule applies to.
///
/// Every refusal names the file. A file that passes names only roles the
/// deployment declares and `context.permissions` admits, only tools `mcp.yaml`
/// publishes to each of those roles, and only tables the deployment tracks.
/// Whether a role can *reach* a table or a column through those tools, and
/// whether an example's arguments are ones its tool accepts for each role,
/// needs the database and is proven by the engine at boot and by `validate`.
pub(crate) fn validate_knowledge_references(metadata: &Metadata) -> Result<(), LoadError> {
    let knowledge = &metadata.knowledge;
    if knowledge.rules.is_empty() && knowledge.examples.is_empty() && knowledge.skills.is_empty() {
        return Ok(());
    }
    // `validate_knowledge` has already refused knowledge without a context.
    let Some(context) = &metadata.mcp.context else {
        return Ok(());
    };
    let references = References {
        metadata,
        context_roles: &context.permissions,
        declared_roles: crate::roles::declared_roles(metadata),
        tables: metadata
            .sources
            .iter()
            .flat_map(|source| &source.tables)
            .map(crate::types::TableEntry::base_name)
            .collect(),
    };
    for rule in &knowledge.rules {
        references
            .rule(rule)
            .map_err(|message| LoadError::Knowledge {
                path: rule.path.clone(),
                message,
            })?;
    }
    for example in &knowledge.examples {
        references
            .example(example)
            .map_err(|message| LoadError::Knowledge {
                path: example.path.clone(),
                message,
            })?;
    }
    for skill in &knowledge.skills {
        references.skill(skill)?;
    }
    Ok(())
}

/// What the composed metadata declares that a knowledge file may name.
struct References<'a> {
    metadata: &'a Metadata,
    context_roles: &'a [String],
    declared_roles: std::collections::BTreeSet<String>,
    /// Every tracked table, by the name an agent sees.
    tables: std::collections::BTreeSet<String>,
}

/// A tool `mcp.yaml` publishes: who to, and — for a table tool — as which
/// operation.
struct PublishedTool<'a> {
    permissions: &'a [String],
    operation: Option<crate::types::McpTableOperationKind>,
}

impl References<'_> {
    /// A skill's roles are declared and served context; every tool it names —
    /// in `metadata.donat-tools`, or in a code span of its Markdown that is a
    /// tool this deployment has — is published to every one of them.
    fn skill(&self, skill: &crate::skills::KnowledgeSkill) -> Result<(), LoadError> {
        let at = |path: PathBuf, message: String| LoadError::Knowledge { path, message };
        let skill_md = skill.path.join(crate::skills::SKILL_FILE);
        self.roles(&skill.roles)
            .map_err(|message| at(skill_md.clone(), message))?;
        for tool in &skill.tools {
            self.skill_tool(tool, &skill.roles)
                .map_err(|message| at(skill_md.clone(), message))?;
        }
        for file in skill.files.iter().filter(|file| file.rel.ends_with(".md")) {
            for (line, name) in crate::skills::code_span_names(&file.text) {
                if !self.is_known_tool(&name) {
                    continue;
                }
                if let Err(message) = self.skill_tool(&name, &skill.roles) {
                    let reason = message
                        .strip_prefix(&format!("tool `{name}` "))
                        .unwrap_or(&message)
                        .to_string();
                    return Err(at(
                        skill.path.join(&file.rel),
                        format!(
                            "invalid knowledge file {}/{}: line {line} names tool `{name}`, which {reason}",
                            skill.name, file.rel
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// A tool a skill may name: a published business tool, or an engine tool
    /// whose section publishes it, judged against that section's roles.
    fn skill_tool(&self, name: &str, roles: &[String]) -> Result<(), String> {
        if let Some(permissions) = self.engine_tool_roles(name) {
            if let Some(role) = roles.iter().find(|role| !self.admits(&permissions, role)) {
                return Err(format!("tool `{name}` is not published to role `{role}`"));
            }
            return Ok(());
        }
        self.tool(name, roles).map(|_| ())
    }

    /// The roles an engine-owned tool is published to, when `name` is one.
    fn engine_tool_roles(&self, name: &str) -> Option<Vec<String>> {
        crate::skills::engine_tool_roles(self.metadata, name)
    }

    /// Whether `name` is a tool this deployment publishes or the engine owns.
    fn is_known_tool(&self, name: &str) -> bool {
        let mcp = &self.metadata.mcp;
        self.engine_tool_roles(name).is_some()
            || mcp.tools.iter().any(|tool| tool.name == name)
            || mcp
                .table_tools
                .iter()
                .flat_map(|table_tool| &table_tool.operations)
                .any(|operation| operation.name == name)
    }

    fn rule(&self, rule: &KnowledgeRule) -> Result<(), String> {
        self.roles(&rule.roles)?;
        for tool in &rule.applies_to.tools {
            // How numbers are asked for is a rule's subject; the tools
            // that list and describe cubes answer nothing a rule is about.
            if tool == crate::cubes::QUERY_CUBE {
                self.metric_tool(tool, &rule.roles)?;
            } else {
                self.tool(tool, &rule.roles)?;
            }
        }
        for table in &rule.applies_to.tables {
            if !self.tables.contains(table) {
                return Err(format!(
                    "applies_to.tables names `{table}`, which is not a tracked table"
                ));
            }
        }
        for entry in &rule.applies_to.columns {
            // The shape was checked when the file was read.
            let table = split_column(entry).map_or(entry.as_str(), |(table, _)| table);
            if !self.tables.contains(table) {
                return Err(format!(
                    "applies_to.columns names `{entry}`, but `{table}` is not a tracked table"
                ));
            }
        }
        Ok(())
    }

    fn example(&self, example: &KnowledgeExample) -> Result<(), String> {
        self.roles(&example.roles)?;
        if example.tool == crate::cubes::QUERY_CUBE {
            return self.metric_example(example);
        }
        let tool = self.tool(&example.tool, &example.roles)?;
        // A table tool's arguments are a fixed list. A saved query's and an
        // action's are their own variables, which the engine checks.
        let Some(operation) = tool.operation else {
            return Ok(());
        };
        let accepted = operation.accepted_arguments();
        if let Some(argument) = example
            .arguments
            .keys()
            .find(|key| !accepted.contains(&key.as_str()))
        {
            return Err(format!(
                "argument `{argument}` is not accepted by tool `{}` (accepted: {})",
                example.tool,
                accepted.join(", ")
            ));
        }
        if let Some(argument) = operation
            .required_arguments()
            .iter()
            .find(|name| !example.arguments.contains_key(**name))
        {
            return Err(format!(
                "tool `{}` requires argument `{argument}`",
                example.tool
            ));
        }
        Ok(())
    }

    /// An example that asks a cube: `query_cube` is published by the
    /// `metrics:` section to every role the example names, and the call names
    /// only arguments the tool takes, a cube and a measure among them.
    ///
    /// Whether the cube is one each role may query, and whether the request
    /// fits it, the engine proves with the call's own parser and validator.
    fn metric_example(&self, example: &KnowledgeExample) -> Result<(), String> {
        let tool = &example.tool;
        self.metric_tool(tool, &example.roles)?;
        let accepted = crate::cubes::QUERY_CUBE_ARGUMENTS;
        if let Some(argument) = example
            .arguments
            .keys()
            .find(|key| !accepted.contains(&key.as_str()))
        {
            return Err(format!(
                "argument `{argument}` is not accepted by tool `{tool}` (accepted: {})",
                accepted.join(", ")
            ));
        }
        if let Some(argument) = ["cube", "measures"]
            .iter()
            .find(|name| !example.arguments.contains_key(**name))
        {
            return Err(format!("tool `{tool}` requires argument `{argument}`"));
        }
        Ok(())
    }

    /// A metric tool is published by the `metrics:` section, to the roles
    /// it names.
    fn metric_tool(&self, tool: &str, roles: &[String]) -> Result<(), String> {
        let Some(metrics) = &self.metadata.mcp.metrics else {
            return Err(format!("tool `{tool}` is not published in mcp.yaml"));
        };
        if let Some(role) = roles
            .iter()
            .find(|role| !self.admits(&metrics.permissions, role))
        {
            return Err(format!("tool `{tool}` is not published to role `{role}`"));
        }
        Ok(())
    }

    /// Every role a file names is one the deployment declares and one the
    /// context tools are published to.
    fn roles(&self, roles: &[String]) -> Result<(), String> {
        for role in roles {
            if !self.declared_roles.contains(role) {
                return Err(format!(
                    "role `{role}` holds no permission anywhere in this deployment"
                ));
            }
            if !self.admits(self.context_roles, role) {
                return Err(format!(
                    "role `{role}` is not in mcp.yaml context.permissions, so this file would never be served to it"
                ));
            }
        }
        Ok(())
    }

    /// A tool a file names is a published business tool, published to every
    /// role the file names.
    fn tool(&self, name: &str, roles: &[String]) -> Result<PublishedTool<'_>, String> {
        if is_context_tool_name(name) {
            return Err(format!(
                "tool `{name}` is one of the engine's context tools; name a published business tool"
            ));
        }
        if crate::cubes::METRIC_TOOL_NAMES.contains(&name) {
            return Err(format!(
                "tool `{name}` is one of the engine's metric tools; name a published business tool"
            ));
        }
        let mcp = &self.metadata.mcp;
        let saved = mcp
            .tools
            .iter()
            .find(|tool| tool.name == name)
            .map(|tool| PublishedTool {
                permissions: &tool.permissions,
                operation: None,
            });
        let published = saved.or_else(|| {
            mcp.table_tools
                .iter()
                .flat_map(|table_tool| &table_tool.operations)
                .find(|operation| operation.name == name)
                .map(|operation| PublishedTool {
                    permissions: &operation.permissions,
                    operation: Some(operation.operation),
                })
        });
        let Some(published) = published else {
            return Err(format!("tool `{name}` is not published in mcp.yaml"));
        };
        if let Some(role) = roles
            .iter()
            .find(|role| !self.admits(published.permissions, role))
        {
            return Err(format!("tool `{name}` is not published to role `{role}`"));
        }
        Ok(published)
    }

    fn admits(&self, permissions: &[String], role: &str) -> bool {
        crate::roles::role_admitted(permissions, &self.metadata.inherited_roles, role)
    }
}

/// Whether `name` is one the engine serves a context tool under: the five
/// that read, or the one that writes. None of them is a business tool, and no
/// published tool may take one.
pub fn is_context_tool_name(name: &str) -> bool {
    CONTEXT_TOOL_NAMES.contains(&name)
        || name == STORE_QUERY_TOOL
        || crate::skills::SKILL_TOOL_NAMES.contains(&name)
        || FACT_TOOL_NAMES.contains(&name)
}

/// The engine's tools over the facts an agent remembers (ADR
/// api-surfaces/030), served to the roles `context.store_query` admits.
pub const FACT_TOOL_NAMES: [&str; 2] = ["remember_fact", "recall_facts"];

/// `<table>.<column>` as its two names, or nothing when the entry is not one
/// table and one column.
pub fn split_column(entry: &str) -> Option<(&str, &str)> {
    let (table, column) = entry.split_once('.')?;
    (!table.is_empty() && !column.is_empty() && !column.contains('.')).then_some((table, column))
}

/// The shape of the `context:` section of `mcp.yaml`, as a message for the
/// loader's own error.
///
/// `metrics` is whether the same file has a `metrics:` section, which leaves
/// the deployment's own text less room.
pub(crate) fn validate_context(
    context: &crate::types::McpContext,
    metrics: bool,
) -> Result<(), String> {
    if context.permissions.is_empty() {
        return Err("context must declare at least one role".to_string());
    }
    if let Some(instructions) = &context.instructions {
        if metrics {
            ceiling(
                "context.instructions beside metrics:",
                instructions.len(),
                MAX_CONTEXT_INSTRUCTIONS_WITH_METRICS_BYTES,
            )?;
        }
        ceiling(
            "context.instructions",
            instructions.len(),
            MAX_CONTEXT_INSTRUCTIONS_BYTES,
        )?;
        // Stricter than a knowledge file: this text is one paragraph of an
        // `initialize` result, where a tab has no business either.
        if let Some(ch) = instructions
            .chars()
            .find(|&ch| ch == '\t' || is_hidden_character(ch))
        {
            return Err(hidden_in("context.instructions", ch));
        }
    }
    if let Some(store) = &context.store_query {
        if store.permissions.is_empty() {
            return Err("context.store_query must declare at least one role".to_string());
        }
        if !is_session_variable(&store.subject) {
            return Err(format!(
                "context.store_query.subject `{}` must be a session variable (X-Donat-…)",
                store.subject
            ));
        }
        // A stored pair belongs to a person. Keyed by a role it would belong
        // to everyone acting in that role: the shared memory this tool does
        // not have.
        if ROLE_VARIABLES.contains(&session_variable_name(&store.subject).as_str()) {
            return Err(format!(
                "context.store_query.subject `{}` names a role, not a person: everyone acting in the role would share one memory",
                store.subject
            ));
        }
        if !(1..=MAX_MEMORY_RETENTION_DAYS).contains(&store.retention_days) {
            return Err(format!(
                "context.store_query.retention_days must be from 1 to {MAX_MEMORY_RETENTION_DAYS}"
            ));
        }
    }
    Ok(())
}

/// The session variables that say which role a request acts in, or may act
/// in, without their prefix.
const ROLE_VARIABLES: [&str; 3] = ["role", "default-role", "allowed-roles"];

/// Whether the session variable `name` says which role a request acts in, or
/// may act in, rather than who is asking.
pub(crate) fn names_a_role(name: &str) -> bool {
    ROLE_VARIABLES.contains(&session_variable_name(name).as_str())
}

/// Whether `a` and `b` name one session variable, under either prefix and in
/// any case.
pub(crate) fn same_session_variable(a: &str, b: &str) -> bool {
    session_variable_name(a) == session_variable_name(b)
}

/// A session variable's name without its prefix, in lower case: the same
/// variable under `X-Donat-` and under `X-Hasura-`.
fn session_variable_name(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    ["x-donat-", "x-hasura-"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(&name)
        .to_string()
}

/// Why a deployment may not track the table stored pairs are kept in, when
/// one of its sources does.
///
/// A tracked table is a resource: a select permission on it would read what
/// the tools prove before they serve, and an insert permission would be a
/// second way to write a pair — one that proves nothing and takes whose it is
/// from the caller. The table is the engine's whether or not this deployment
/// lets anyone store yet.
pub(crate) fn tracked_store_table(metadata: &Metadata) -> Option<String> {
    let source = metadata.sources.iter().find(|source| {
        source.tables.iter().any(|entry| {
            entry.table.schema() == STORE_TABLE_SCHEMA && entry.table.name() == STORE_TABLE_NAME
        })
    })?;
    Some(format!(
        "table `{STORE_TABLE_SCHEMA}.{STORE_TABLE_NAME}` is tracked in source `{}`; it holds what agents stored through {STORE_QUERY_TOOL}, and only the engine reads or writes it: remove it from the source's tables",
        source.name
    ))
}

/// The source whose database holds what `store_query` records, or nothing
/// when the deployment publishes no such tool: the one
/// `context.store_query.source` names, else the tenanted source, else
/// `default`.
///
/// The tenanted source comes first among the defaults because a stored pair
/// carries the tenant it was stored for, and erasing a tenant is one
/// connection to one database.
pub fn stored_query_source(metadata: &Metadata) -> Option<&str> {
    let store = metadata.mcp.context.as_ref()?.store_query.as_ref()?;
    Some(match (&store.source, &metadata.tenancy) {
        (Some(source), _) => source,
        (None, Some(tenancy)) => &tenancy.source,
        (None, None) => DEFAULT_STORE_SOURCE,
    })
}

/// What `context.store_query` names, checked against the composition that
/// will serve it: its roles, and the source the pairs are kept in.
pub(crate) fn validate_store_query_references(metadata: &Metadata) -> Result<(), String> {
    let Some(context) = &metadata.mcp.context else {
        return Ok(());
    };
    let Some(store) = &context.store_query else {
        return Ok(());
    };
    let declared = crate::roles::declared_roles(metadata);
    for role in &store.permissions {
        // A role nothing grants anything to is, most often, a misspelling:
        // said first, because "not in context.permissions" would send the
        // analyst to add the misspelling there.
        if !declared.contains(role) {
            return Err(format!(
                "context.store_query role `{role}` holds no permission anywhere in this deployment"
            ));
        }
        if !crate::roles::role_admitted(&context.permissions, &metadata.inherited_roles, role) {
            return Err(format!(
                "context.store_query role `{role}` is not in context.permissions, so it could store queries it could never recall"
            ));
        }
    }
    // Nor to a tenant: keyed by the tenant's own variable, a pair would be
    // everybody's in the tenant.
    if let Some(tenancy) = &metadata.tenancy
        && session_variable_name(&tenancy.variable) == session_variable_name(&store.subject)
    {
        return Err(format!(
            "context.store_query.subject `{}` is the tenant of tenancy.yaml, not a person: everyone in the tenant would share one memory",
            store.subject
        ));
    }
    let Some(name) = stored_query_source(metadata) else {
        return Ok(());
    };
    let Some(source) = metadata.sources.iter().find(|source| source.name == name) else {
        return Err(format!(
            "context.store_query.source `{name}` is not a source of this deployment"
        ));
    };
    if source.kind != crate::types::SourceKind::Postgres {
        return Err(format!(
            "context.store_query.source `{name}` is not a Postgres source; stored queries are kept in Postgres"
        ));
    }
    if let Some(tenancy) = &metadata.tenancy
        && tenancy.source != name
    {
        return Err(format!(
            "context.store_query.source must be the tenanted source `{}`, so that erasing a tenant erases what it stored",
            tenancy.source
        ));
    }
    Ok(())
}

/// Whether `name` is a session variable: what a verified token or an
/// authentication hook puts in a session, under either prefix.
pub(crate) fn is_session_variable(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["x-donat-", "x-hasura-"]
        .iter()
        .any(|prefix| name.len() > prefix.len() && name.starts_with(prefix))
}

/// The question of a pair an agent stores, without the space around it: one
/// line of at most [`MAX_QUESTION_BYTES`] that holds nothing a reader cannot
/// see.
///
/// What an agent stores is text another call will hand to a model, and nobody
/// reviewed it. It is held to what a knowledge file's question is held to,
/// and to one thing more: a question is one line, so a tab is refused with
/// every other control character.
pub fn check_stored_question(question: &str) -> Result<&str, String> {
    const FIELD: &str = "nl_query";
    let question = question.trim();
    if question.is_empty() {
        return Err(format!("{FIELD} must be a non-empty string"));
    }
    if question.chars().any(is_line_ending) {
        return Err(format!("{FIELD} must be one line"));
    }
    if question.len() > MAX_QUESTION_BYTES {
        return Err(format!(
            "{FIELD} must be at most {MAX_QUESTION_BYTES} bytes"
        ));
    }
    match question
        .chars()
        .find(|&ch| ch.is_control() || is_hidden_format_character(ch))
    {
        Some(ch) => Err(hidden_in(FIELD, ch)),
        None => Ok(question),
    }
}

/// The tool name of a pair an agent stores: nothing in it a reader cannot
/// see. Whether it is a tool at all is the engine's to say, and it says so by
/// repeating the name.
pub fn check_stored_tool(tool: &str) -> Result<(), String> {
    visible("tool", tool)
}

/// The arguments of a pair an agent stores, held to what an example's are: at
/// most [`MAX_ARGUMENTS_BYTES`] encoded, and no key or string in them that
/// holds a character a reader cannot see.
pub fn check_stored_arguments(
    arguments: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    check_arguments(arguments)
}

/// The arguments of a call that waits for a person: no key or string in them
/// that holds a character a reader cannot see — what is asked is shown to the
/// person who decides, and to their agent. Their size is the caller's to
/// bound.
pub fn check_visible_arguments(
    arguments: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    // Keys and string values alike: the encoded form escapes a control
    // character but writes a direction override as it is.
    match arguments
        .iter()
        .find_map(|(key, value)| first_hidden(key).or_else(|| hidden_text(value)))
    {
        Some(ch) => Err(hidden_in("arguments", ch)),
        None => Ok(()),
    }
}

/// The tags of a pair an agent stores, held to what an example's are.
pub fn check_stored_tags(tags: &[String]) -> Result<(), String> {
    check_tags(tags)
}

/// The arguments of a tool call that is kept: within their ceiling once
/// encoded, and visible throughout.
fn check_arguments(arguments: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    let encoded = serde_json::to_string(arguments).map_err(|error| error.to_string())?;
    ceiling("arguments", encoded.len(), MAX_ARGUMENTS_BYTES)?;
    check_visible_arguments(arguments)
}

/// The ceilings on a whole `knowledge/` directory, or on a whole composition.
fn check_totals(root: &Path, rules: usize, examples: usize, bytes: u64) -> Result<(), LoadError> {
    for (dir, count) in [(RULES_DIR, rules), (EXAMPLES_DIR, examples)] {
        if count > MAX_KNOWLEDGE_FILES {
            return Err(LoadError::Knowledge {
                path: root.join(dir),
                message: format!(
                    "{dir}/ holds {count} files; at most {MAX_KNOWLEDGE_FILES} are allowed"
                ),
            });
        }
    }
    if bytes > MAX_KNOWLEDGE_BYTES {
        return Err(LoadError::Knowledge {
            path: root.to_path_buf(),
            message: format!(
                "knowledge/ is {bytes} bytes; at most {MAX_KNOWLEDGE_BYTES} are allowed"
            ),
        });
    }
    Ok(())
}

/// The `<stem>.md` files of `rules/` or `examples/`, in name order.
fn knowledge_files(dir: &Path) -> Result<Vec<(String, PathBuf)>, LoadError> {
    let mut files = Vec::new();
    for path in sorted_entries(dir)? {
        let name = file_name(&path);
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            return Err(refused(&first_file_in(&path)?, UNEXPECTED_FILE));
        }
        if name.ends_with(TEST_FILE_SUFFIX) {
            continue;
        }
        let Some(stem) = name.strip_suffix(FILE_SUFFIX) else {
            return Err(refused(&path, UNEXPECTED_FILE));
        };
        if !is_knowledge_id(stem) {
            return Err(refused(&path, BAD_FILE_NAME));
        }
        files.push((stem.to_string(), path));
    }
    Ok(files)
}

/// The file to name when a directory nothing reads is found: the first one in
/// it, or the directory itself when it holds none.
fn first_file_in(dir: &Path) -> Result<PathBuf, LoadError> {
    for path in sorted_entries(dir)? {
        if file_name(&path).starts_with('.') {
            continue;
        }
        // A link is named, not followed: a link back up the tree would
        // otherwise be walked forever.
        if path.symlink_metadata().is_ok_and(|entry| entry.is_dir()) {
            return first_file_in(&path);
        }
        return Ok(path);
    }
    Ok(dir.to_path_buf())
}

pub(crate) fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>, LoadError> {
    let io = |source| LoadError::Io {
        path: dir.to_path_buf(),
        source,
    };
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(io)? {
        entries.push(entry.map_err(io)?.path());
    }
    entries.sort();
    Ok(entries)
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn read(path: &Path) -> Result<String, LoadError> {
    std::fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn refused(path: &Path, message: &str) -> LoadError {
    LoadError::Knowledge {
        path: path.to_path_buf(),
        message: message.to_string(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFrontMatter {
    description: String,
    roles: Vec<String>,
    #[serde(default)]
    applies_to: KnowledgeAppliesTo,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExampleFrontMatter {
    question: String,
    tool: String,
    arguments: serde_json::Map<String, serde_json::Value>,
    roles: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    source: Option<String>,
}

fn parse_rule(id: String, path: &Path, text: &str) -> Result<KnowledgeRule, String> {
    let (front, body): (RuleFrontMatter, String) = parse_file(text)?;
    one_line("description", &front.description, MAX_DESCRIPTION_BYTES)?;
    check_roles(&front.roles)?;
    for (field, names) in [
        ("applies_to.tools", &front.applies_to.tools),
        ("applies_to.tables", &front.applies_to.tables),
        ("applies_to.columns", &front.applies_to.columns),
    ] {
        for name in names {
            visible(field, name)?;
        }
    }
    for entry in &front.applies_to.columns {
        if split_column(entry).is_none() {
            return Err(format!(
                "applies_to.columns entry `{entry}` must be <table>.<column>"
            ));
        }
    }
    if !body.chars().any(is_visible_character) {
        return Err("the rule's body must not be empty".to_string());
    }
    ceiling("body", body.len(), MAX_RULE_BODY_BYTES)?;
    Ok(KnowledgeRule {
        id,
        path: path.to_path_buf(),
        description: front.description,
        roles: front.roles,
        applies_to: front.applies_to,
        body,
    })
}

fn parse_example(id: String, path: &Path, text: &str) -> Result<KnowledgeExample, String> {
    let (front, notes): (ExampleFrontMatter, String) = parse_file(text)?;
    one_line("question", &front.question, MAX_QUESTION_BYTES)?;
    visible("tool", &front.tool)?;
    check_arguments(&front.arguments)?;
    check_roles(&front.roles)?;
    check_tags(&front.tags)?;
    if let Some(source) = &front.source {
        one_line("source", source, MAX_SOURCE_BYTES)?;
        // A file is written by a person. The label an agent's own pairs are
        // served under is not one it may borrow.
        if source.trim() == AGENT_SOURCE {
            return Err(format!(
                "source `{AGENT_SOURCE}` is reserved for queries an agent stored"
            ));
        }
        // What a dump wrote is an agent's call until a person has read it.
        // The marker is how the loader knows nobody has.
        if source.trim() == DUMPED_SOURCE {
            return Err(format!(
                "source `{DUMPED_SOURCE}` marks a file `donat memory dump` wrote from what an agent stored, and nobody has reviewed it: read the question and the call, and when they are what you would have written, set a source of your own"
            ));
        }
    }
    ceiling("body", notes.len(), MAX_EXAMPLE_BODY_BYTES)?;
    Ok(KnowledgeExample {
        id,
        path: path.to_path_buf(),
        question: front.question,
        tool: front.tool,
        arguments: front.arguments,
        roles: front.roles,
        tags: front.tags,
        source: front.source,
        notes,
    })
}

/// What an example file on disk says of itself, as the loader reads it: the
/// question it asks, the call it pairs with it where the file names one, who
/// it says wrote it, and the notes below its front matter.
#[derive(Debug, Clone, PartialEq)]
pub struct ExampleOnDisk {
    pub question: String,
    pub tool: Option<String>,
    pub arguments: Option<serde_json::Map<String, serde_json::Value>>,
    pub source: Option<String>,
    pub notes: String,
}

impl ExampleOnDisk {
    /// Whether `donat memory dump` wrote this file and nobody has reviewed it
    /// since: its source is still the dump's marker.
    pub fn is_unreviewed_dump(&self) -> bool {
        self.source
            .as_deref()
            .is_some_and(|source| source.trim() == DUMPED_SOURCE)
    }
}

/// An example file as [`ExampleOnDisk`] — or nothing when `text` is not a file
/// the loader could read a question from.
///
/// For a writer that must not clobber a file: `donat memory dump` rewrites an
/// example only where the file asks the same question and was itself written
/// by a dump, and keeps the notes added to it. The split is the loader's own,
/// so "the same file" means the same thing to both. Only the question is
/// required: a file with keys an example does not have still says what it
/// asks.
pub fn example_on_disk(text: &str) -> Option<ExampleOnDisk> {
    #[derive(Deserialize)]
    struct Asked {
        question: String,
        #[serde(default)]
        tool: Option<String>,
        #[serde(default)]
        arguments: Option<serde_json::Map<String, serde_json::Value>>,
        #[serde(default)]
        source: Option<String>,
    }
    let FrontMatter { yaml, body, .. } = split_front_matter(text).ok()?;
    let asked: Asked = serde_yaml::from_str(&yaml).ok()?;
    Some(ExampleOnDisk {
        question: asked.question,
        tool: asked.tool,
        arguments: asked.arguments,
        source: asked.source,
        notes: body,
    })
}

/// One knowledge file as its typed front matter and its body.
fn parse_file<T: serde::de::DeserializeOwned>(text: &str) -> Result<(T, String), String> {
    // The raw text first, so that the refusal can name a line, and so that
    // nothing a reviewer could not see is ever handed to the YAML parser. A
    // byte-order mark that opens the file is how an editor marks UTF-8, not
    // text; anywhere else it is a character nobody can see.
    let scanned = text.strip_prefix('\u{feff}').unwrap_or(text);
    if let Some((index, ch)) = split_lines(scanned)
        .enumerate()
        .find_map(|(index, line)| first_hidden(line).map(|ch| (index, ch)))
    {
        return Err(hidden_in(&format!("line {}", index + 1), ch));
    }
    let FrontMatter {
        yaml,
        body,
        first_line,
    } = split_front_matter(text)?;
    // Parsed behind as many blank lines as precede it in the file, so that the
    // line a YAML error reports is the line the analyst opens.
    let padded = format!("{}{yaml}", "\n".repeat(first_line - 1));
    let front = serde_yaml::from_str(&padded)
        .map_err(|error| format!("front matter is not valid: {error}"))?;
    Ok((front, body))
}

/// A leading `---` block and what follows it.
pub(crate) struct FrontMatter {
    /// The lines between the fences, joined with `\n`.
    pub(crate) yaml: String,
    /// Everything after the closing fence, with `\n` line endings and no
    /// surrounding whitespace.
    pub(crate) body: String,
    /// The 1-based line of the file the block's first line is on.
    first_line: usize,
}

/// Split a leading `---` fenced block off `text`.
///
/// A byte-order mark and leading whitespace are skipped. The block closes at
/// the next line that is `---` once its trailing whitespace is trimmed, so an
/// indented `---` inside a block scalar does not close it. A text that does not
/// open with a fence, or whose fence never closes, is an error.
pub(crate) fn split_front_matter(text: &str) -> Result<FrontMatter, &'static str> {
    let opening = text.trim_start_matches('\u{feff}').trim_start();
    let skipped = &text[..text.len() - opening.len()];
    let mut lines = split_lines(opening);
    if lines.next().map(str::trim_end) != Some(FRONT_MATTER_FENCE) {
        return Err(MISSING_FRONT_MATTER);
    }
    let mut block = Vec::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim_end() == FRONT_MATTER_FENCE {
            closed = true;
            break;
        }
        block.push(line);
    }
    if !closed {
        return Err(UNCLOSED_FRONT_MATTER);
    }
    let body = lines.collect::<Vec<_>>().join("\n");
    Ok(FrontMatter {
        yaml: block.join("\n"),
        body: body.trim().to_string(),
        // The fence is on the line after every line ending that was skipped.
        first_line: skipped.chars().filter(|&ch| is_line_ending(ch)).count()
            - skipped.matches("\r\n").count()
            + 2,
    })
}

/// The lines of `text`, without their endings: `\n`, `\r\n`, a bare `\r`,
/// U+2028 and U+2029 each end a line, so a file saved with CR-only line endings
/// is not read as a single line. A final line ending does not open an empty
/// last line.
fn split_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let Some((at, boundary)) = rest.char_indices().find(|&(_, ch)| is_line_ending(ch)) else {
            return Some(std::mem::take(&mut rest));
        };
        let line = &rest[..at];
        let mut next = at + boundary.len_utf8();
        if boundary == '\r' && rest[next..].starts_with('\n') {
            next += 1;
        }
        rest = &rest[next..];
        Some(line)
    })
}

pub(crate) fn is_line_ending(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `^[a-z0-9][a-z0-9_-]{0,63}$`
fn is_knowledge_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    let allowed = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    !bytes.is_empty()
        && bytes.len() <= 64
        && allowed(&bytes[0])
        && bytes[1..]
            .iter()
            .all(|b| allowed(b) || *b == b'_' || *b == b'-')
}

/// A character that can hide text from the person reviewing a file: a control
/// character other than a tab or a newline, one that changes the direction
/// text is displayed in, or one that is not displayed at all.
pub(crate) fn is_hidden_character(ch: char) -> bool {
    (ch.is_control() && ch != '\t' && ch != '\n') || is_hidden_format_character(ch)
}

/// A character that is text and that a reviewer cannot see for what it is: a
/// bidirectional formatting character or an invisible one. The one definition
/// of the set — a knowledge file is refused for one at load, and the schema
/// text drops one from every comment and name it renders.
pub fn is_hidden_format_character(ch: char) -> bool {
    is_bidi_control(ch) || is_invisible_character(ch)
}

/// A bidirectional formatting character: one that changes the direction the
/// text after it is displayed in, so that what a reviewer reads is not what is
/// there.
pub fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// A character that puts nothing on the page and is still text to a model:
/// the usual carriers of a sentence a reviewer is not shown. The zero-width
/// space, non-joiner and joiner, the word joiner, the byte-order mark where
/// it is not the first character of a file, the soft hyphen, and the Unicode
/// tag characters, which spell ASCII invisibly.
pub fn is_invisible_character(ch: char) -> bool {
    matches!(
        ch,
        '\u{00ad}'
            | '\u{200b}'..='\u{200d}'
            | '\u{2060}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

/// Whether `ch` puts ink on the page: not whitespace, and not one of the
/// characters that are text without being visible.
pub(crate) fn is_visible_character(ch: char) -> bool {
    !ch.is_whitespace() && !is_invisible_character(ch)
}

/// The first hidden character of `text`, when it has one.
fn first_hidden(text: &str) -> Option<char> {
    text.chars().find(|&ch| is_hidden_character(ch))
}

/// The first hidden character in a value's keys and strings.
fn hidden_text(value: &serde_json::Value) -> Option<char> {
    match value {
        serde_json::Value::String(text) => first_hidden(text),
        serde_json::Value::Array(items) => items.iter().find_map(hidden_text),
        serde_json::Value::Object(fields) => fields
            .iter()
            .find_map(|(key, value)| first_hidden(key).or_else(|| hidden_text(value))),
        _ => None,
    }
}

/// The refusal for a hidden character. One nobody can see is named by its
/// code point, because the analyst cannot find it by looking.
pub(crate) fn hidden_in(subject: &str, ch: char) -> String {
    if is_invisible_character(ch) {
        format!(
            "{subject} contains an invisible character (U+{:04X})",
            u32::from(ch)
        )
    } else {
        format!("{subject} contains a control or bidirectional formatting character")
    }
}

/// A YAML escape puts a character in a value without putting it in the file,
/// so a parsed value is checked as well as the raw text.
fn visible(field: &str, value: &str) -> Result<(), String> {
    match first_hidden(value) {
        Some(ch) => Err(hidden_in(field, ch)),
        None => Ok(()),
    }
}

pub(crate) fn ceiling(field: &str, bytes: usize, max: usize) -> Result<(), String> {
    if bytes > max {
        return Err(format!(
            "{field} is {bytes} bytes; at most {max} are allowed"
        ));
    }
    Ok(())
}

/// A field that is shown on one line: present, one line, within its ceiling.
pub(crate) fn one_line(field: &str, value: &str, max: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.chars().any(is_line_ending) {
        return Err(format!("{field} must be one line of at most {max} bytes"));
    }
    ceiling(field, value.len(), max)?;
    visible(field, value)
}

fn check_roles(roles: &[String]) -> Result<(), String> {
    if roles.is_empty() {
        return Err("roles must name at least one role".to_string());
    }
    roles.iter().try_for_each(|role| visible("roles", role))
}

fn check_tags(tags: &[String]) -> Result<(), String> {
    if tags.len() > MAX_TAGS {
        return Err(format!(
            "tags holds {} tags; at most {MAX_TAGS} are allowed",
            tags.len()
        ));
    }
    for tag in tags {
        visible("tags", tag)?;
        let length = tag.chars().count();
        if length == 0
            || length > MAX_TAG_CHARS
            || !tag
                .chars()
                .all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err(format!(
                "tag `{tag}` must be 1 to {MAX_TAG_CHARS} letters, digits, `-` or `_`"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// A fresh, empty directory standing in for a metadata directory.
    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "donat_metadata_knowledge_{tag}_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    const RULE: &str = "\
---
description: A pet can be bought only while its status is \"available\".
roles: [customer, staff]
applies_to:
  tools: [catalogue_search]
  tables: [pet]
  columns: [pet.status]
---
A pet's `status` is one of three values.

Answer from the status and nothing else.
";

    const EXAMPLE: &str = "\
---
question: Which pets are for sale right now?
tool: catalogue_search
arguments:
  limit: 10
roles: [customer]
tags: [catalogue]
source: analyst, interview with the shop manager
---
\"For sale\" means status available.
";

    fn rule(text: &str) -> Result<KnowledgeRule, String> {
        parse_rule("rule:x".to_string(), Path::new("x.md"), text)
    }

    fn example(text: &str) -> Result<KnowledgeExample, String> {
        parse_example("example:x".to_string(), Path::new("x.md"), text)
    }

    /// A rule file with the given front matter lines and body.
    fn rule_with(front: &str, body: &str) -> String {
        format!("---\n{front}\n---\n{body}\n")
    }

    /// What the loader says about one file, as the analyst reads it.
    fn refusal_of(rel: &str, content: &str) -> (PathBuf, String) {
        let root = tempdir("refusal");
        write(&root, rel, content);
        let error = load_knowledge(&root)
            .expect_err("the file must be refused")
            .to_string();
        (root.join(rel), error)
    }

    fn named(path: &Path, message: &str) -> String {
        format!("invalid knowledge file {}: {message}", path.display())
    }

    #[test]
    fn rules_and_examples_load_in_file_name_order() {
        let root = tempdir("load");
        write(&root, "knowledge/rules/returns-window.md", RULE);
        write(&root, "knowledge/rules/buyable-pets.md", RULE);
        write(&root, "knowledge/examples/for-sale.md", EXAMPLE);

        let knowledge = load_knowledge(&root).expect("the directory loads");

        assert!(knowledge.is_declared());
        assert_eq!(knowledge.directories, vec![root.join("knowledge")]);
        let ids: Vec<&str> = knowledge
            .rules
            .iter()
            .map(|rule| rule.id.as_str())
            .collect();
        assert_eq!(ids, ["rule:buyable-pets", "rule:returns-window"]);

        let rule = &knowledge.rules[0];
        assert_eq!(rule.path, root.join("knowledge/rules/buyable-pets.md"));
        assert_eq!(
            rule.description,
            "A pet can be bought only while its status is \"available\"."
        );
        assert_eq!(rule.roles, ["customer", "staff"]);
        assert_eq!(rule.applies_to.tools, ["catalogue_search"]);
        assert_eq!(rule.applies_to.tables, ["pet"]);
        assert_eq!(rule.applies_to.columns, ["pet.status"]);
        assert_eq!(
            rule.body,
            "A pet's `status` is one of three values.\n\nAnswer from the status and nothing else."
        );

        assert_eq!(knowledge.examples.len(), 1);
        let example = &knowledge.examples[0];
        assert_eq!(example.id, "example:for-sale");
        assert_eq!(example.question, "Which pets are for sale right now?");
        assert_eq!(example.tool, "catalogue_search");
        assert_eq!(
            serde_json::Value::Object(example.arguments.clone()),
            serde_json::json!({ "limit": 10 })
        );
        assert_eq!(example.roles, ["customer"]);
        assert_eq!(example.tags, ["catalogue"]);
        assert_eq!(
            example.source.as_deref(),
            Some("analyst, interview with the shop manager")
        );
        assert_eq!(example.notes, "\"For sale\" means status available.");

        let sizes = (RULE.len() * 2 + EXAMPLE.len()) as u64;
        assert_eq!(knowledge.bytes, sizes);
    }

    #[test]
    fn a_metadata_directory_without_knowledge_declares_none() {
        let root = tempdir("absent");
        let knowledge = load_knowledge(&root).expect("nothing to load");
        assert!(!knowledge.is_declared());
        assert!(knowledge.rules.is_empty() && knowledge.examples.is_empty());
    }

    #[test]
    fn an_example_file_on_disk_is_read_as_the_loader_reads_it() {
        let asked = |text: &str| example_on_disk(text).map(|file| (file.question, file.notes));
        let file = "---\nquestion: Which pets have we sold?\ntool: inventory_lookup\narguments: { limit: 5 }\nroles: [staff]\nsource: analyst\n---\n\nCount refunds as sold.\n";
        assert_eq!(
            example_on_disk(file),
            Some(ExampleOnDisk {
                question: "Which pets have we sold?".to_string(),
                tool: Some("inventory_lookup".to_string()),
                arguments: serde_json::json!({ "limit": 5 }).as_object().cloned(),
                source: Some("analyst".to_string()),
                notes: "Count refunds as sold.".to_string(),
            })
        );
        // The split is the loader's: a byte-order mark and blank lines before
        // the fence, CRLF line endings, a quoted question.
        assert_eq!(
            asked("\u{feff}\r\n---\r\nquestion: \"yes: or #no?\"\r\ntool: t\r\n---\r\n"),
            Some(("yes: or #no?".to_string(), String::new()))
        );
        // Only the question is asked for: a file with keys an example does
        // not have still says what it asks.
        assert_eq!(
            example_on_disk("---\nquestion: q\nowner: somebody\n---\nnotes"),
            Some(ExampleOnDisk {
                question: "q".to_string(),
                tool: None,
                arguments: None,
                source: None,
                notes: "notes".to_string(),
            })
        );
        // What is not a file with a question says nothing.
        for text in [
            "",
            "Notes, with no front matter.\n",
            "---\nquestion: never closed\n",
            "---\ndescription: a rule\nroles: [staff]\n---\nbody\n",
            "---\nquestion: [not, text]\n---\n",
            "---\n: : :\n---\n",
        ] {
            assert_eq!(example_on_disk(text), None, "{text:?}");
        }
        // A file a dump wrote says so until a person changes its source.
        let dumped = |source: &str| {
            example_on_disk(&format!("---\nquestion: q\nsource: {source}\n---\n"))
                .expect("a file with a question")
                .is_unreviewed_dump()
        };
        assert!(dumped("stored query"));
        assert!(dumped("\" stored query \""));
        assert!(!dumped("analyst"));
        assert!(
            !example_on_disk("---\nquestion: q\n---\n")
                .expect("a file with a question")
                .is_unreviewed_dump()
        );
        assert_eq!(DUMPED_SOURCE, "stored query");
    }

    #[test]
    fn front_matter_skips_bom_and_leading_blank_lines() {
        let split = split_front_matter("\u{feff}\n\n---\na: 1\n---\nbody\n").expect("splits");
        assert_eq!(split.yaml, "a: 1");
        assert_eq!(split.body, "body");
        // The fence is on the file's third line, so the YAML starts on the fourth.
        assert_eq!(split.first_line, 4);

        let split = split_front_matter("---   \na: 1\n---\t\n\n  body  \n\n").expect("splits");
        assert_eq!(split.yaml, "a: 1");
        assert_eq!(split.body, "body");
        assert_eq!(split.first_line, 2);
    }

    #[test]
    fn indented_fence_does_not_close_front_matter() {
        let split =
            split_front_matter("---\nnote: |\n  ---\n  still the note\nb: 2\n---\nbody\n---\n")
                .expect("splits");
        assert_eq!(split.yaml, "note: |\n  ---\n  still the note\nb: 2");
        // Only the first closing fence closes; a later one is body text.
        assert_eq!(split.body, "body\n---");
    }

    #[test]
    fn unclosed_front_matter_is_an_error() {
        assert_eq!(
            split_front_matter("---\na: 1\nbody\n").err(),
            Some("front matter is not closed by a '---' line")
        );
        assert_eq!(
            split_front_matter("a: 1\n---\nbody\n").err(),
            Some("front matter is missing: the file must open with a '---' line")
        );
        assert_eq!(
            split_front_matter("").err(),
            Some("front matter is missing: the file must open with a '---' line")
        );

        let (path, error) = refusal_of(
            "knowledge/rules/open.md",
            "---\ndescription: Never closed.\nroles: [staff]\nThe body.\n",
        );
        assert_eq!(
            error,
            named(&path, "front matter is not closed by a '---' line")
        );
        let (path, error) = refusal_of("knowledge/examples/bare.md", "Just prose.\n");
        assert_eq!(
            error,
            named(
                &path,
                "front matter is missing: the file must open with a '---' line"
            )
        );
    }

    #[test]
    fn cr_only_and_paragraph_separator_line_endings_split() {
        let lines: Vec<&str> = split_lines("a\rb\r\nc\u{2028}d\u{2029}e\nf").collect();
        assert_eq!(lines, ["a", "b", "c", "d", "e", "f"]);
        assert_eq!(split_lines("").count(), 0);
        assert_eq!(split_lines("a\n").collect::<Vec<_>>(), ["a"]);
        assert_eq!(split_lines("a\n\nb").collect::<Vec<_>>(), ["a", "", "b"]);

        // A file saved with CR-only line endings still loads, and its body
        // comes out with ordinary newlines.
        let loaded = rule(&RULE.replace('\n', "\r")).expect("a CR-only file loads");
        assert_eq!(loaded.roles, ["customer", "staff"]);
        assert_eq!(
            loaded.body,
            "A pet's `status` is one of three values.\n\nAnswer from the status and nothing else."
        );
        let loaded = rule(&RULE.replace('\n', "\r\n")).expect("a CRLF file loads");
        assert_eq!(loaded.applies_to.columns, ["pet.status"]);

        // A vertical tab or a form feed is not a line ending here: it stays
        // inside its line, where it is refused as a control character.
        assert_eq!(split_lines("a\u{0b}b\u{0c}c").count(), 1);
    }

    #[test]
    fn unknown_front_matter_key_names_the_file() {
        let (path, error) = refusal_of(
            "knowledge/rules/typo.md",
            &rule_with(
                "description: A rule.\nrolez: [staff]\nroles: [staff]",
                "Body.",
            ),
        );
        assert!(
            error.starts_with(&named(
                &path,
                "front matter is not valid: unknown field `rolez`"
            )),
            "{error}"
        );

        // An example is a tool call; a key that is not part of one is refused
        // by name rather than dropped with the file.
        let (path, error) = refusal_of(
            "knowledge/examples/typo.md",
            "---\nquestion: Which pets are sold?\nsql: select 1\ntool: t\narguments: {}\nroles: [staff]\n---\n",
        );
        assert!(
            error.starts_with(&named(
                &path,
                "front matter is not valid: unknown field `sql`"
            )),
            "{error}"
        );

        // A missing required key is the same kind of refusal.
        let (path, error) = refusal_of(
            "knowledge/examples/no-tool.md",
            "---\nquestion: Which pets are sold?\narguments: {}\nroles: [staff]\n---\n",
        );
        assert!(
            error.starts_with(&named(
                &path,
                "front matter is not valid: missing field `tool`"
            )),
            "{error}"
        );
        let error = rule(&rule_with("description: A rule.", "Body.")).unwrap_err();
        assert!(
            error.starts_with("front matter is not valid: missing field `roles`"),
            "{error}"
        );
        let error = rule(&rule_with(
            "description: A rule.\nroles: [staff]\napplies_to:\n  views: [v]",
            "Body.",
        ))
        .unwrap_err();
        assert!(error.contains("unknown field `views`"), "{error}");
        // Arguments are an object, never a list or a string.
        let error = example(
            "---\nquestion: Which pets are sold?\ntool: t\narguments: [1]\nroles: [staff]\n---\n",
        )
        .unwrap_err();
        assert!(error.starts_with("front matter is not valid: "), "{error}");
    }

    #[test]
    fn yaml_errors_point_at_the_file_line() {
        // Two blank lines, the fence, a good key, then the unknown key: line 5.
        let error =
            rule("\n\n---\ndescription: A rule.\nrolez: [staff]\nroles: [staff]\n---\nBody.\n")
                .unwrap_err();
        assert!(error.contains("unknown field `rolez`"), "{error}");
        assert!(error.contains("line 5"), "{error}");
    }

    #[test]
    fn file_name_must_be_a_slug() {
        for good in [
            "a",
            "0",
            "returns-window",
            "sold_last_week",
            &"a".repeat(64),
        ] {
            assert!(is_knowledge_id(good), "{good}");
        }
        for bad in [
            "",
            "-a",
            "_a",
            "A",
            "returns window",
            "returns.window",
            "x\u{e9}",
            &"a".repeat(65),
        ] {
            assert!(!is_knowledge_id(bad), "{bad}");
        }

        let message = "file name must be [a-z0-9][a-z0-9_-]{0,63} followed by .md";
        let (path, error) = refusal_of("knowledge/rules/Returns Window.md", RULE);
        assert_eq!(error, named(&path, message));
        let (path, error) = refusal_of("knowledge/examples/-for-sale.md", EXAMPLE);
        assert_eq!(error, named(&path, message));
        let (path, error) = refusal_of(&format!("knowledge/rules/{}.md", "a".repeat(65)), RULE);
        assert_eq!(error, named(&path, message));
    }

    #[test]
    fn empty_roles_are_refused() {
        let (path, error) = refusal_of(
            "knowledge/rules/nobody.md",
            &rule_with("description: A rule.\nroles: []", "Body."),
        );
        assert_eq!(error, named(&path, "roles must name at least one role"));

        let error = example(
            "---\nquestion: Which pets are sold?\ntool: t\narguments: {}\nroles: []\n---\n",
        )
        .unwrap_err();
        assert_eq!(error, "roles must name at least one role");
    }

    #[test]
    fn applies_to_columns_must_be_table_dot_column() {
        for entry in ["status", "public.pet.status", ".status", "pet.", "."] {
            let front = format!(
                "description: A rule.\nroles: [staff]\napplies_to:\n  columns: [pet.status, \"{entry}\"]"
            );
            assert_eq!(
                rule(&rule_with(&front, "Body.")).unwrap_err(),
                format!("applies_to.columns entry `{entry}` must be <table>.<column>"),
            );
        }

        let rule = rule(&rule_with(
            "description: A rule.\nroles: [staff]\napplies_to:\n  columns: [pet.status, order_item.label]",
            "Body.",
        ))
        .expect("both entries are a table and a column");
        assert_eq!(rule.applies_to.columns, ["pet.status", "order_item.label"]);
    }

    #[test]
    fn one_line_fields_refuse_empty_and_multi_line() {
        let description = "description must be one line of at most 256 bytes";
        for front in [
            "description: \"\"\nroles: [staff]",
            "description: \"   \"\nroles: [staff]",
            "description: |\n  first\n  second\nroles: [staff]",
        ] {
            assert_eq!(rule(&rule_with(front, "Body.")).unwrap_err(), description);
        }

        let example_with = |front: &str| {
            example(&format!(
                "---\n{front}\ntool: t\narguments: {{}}\nroles: [staff]\n---\n"
            ))
        };
        assert_eq!(
            example_with("question: \"\"").unwrap_err(),
            "question must be one line of at most 512 bytes"
        );
        assert_eq!(
            example_with("question: |\n  first\n  second").unwrap_err(),
            "question must be one line of at most 512 bytes"
        );
        assert_eq!(
            example_with("question: Which pets are sold?\nsource: |\n  one\n  two").unwrap_err(),
            "source must be one line of at most 128 bytes"
        );
        // A folded scalar is one line, however it was wrapped in the file.
        let folded = example_with("question: >-\n  Which pets\n  are sold?").expect("loads");
        assert_eq!(folded.question, "Which pets are sold?");
        assert_eq!(folded.source, None);
        assert_eq!(folded.notes, "");
    }

    #[test]
    fn empty_rule_body_is_refused() {
        let front = "description: A rule.\nroles: [staff]";
        for body in ["", "   \n\t\n", "\u{3000}\u{a0}"] {
            assert_eq!(
                rule(&rule_with(front, body)).unwrap_err(),
                "the rule's body must not be empty"
            );
        }
        // A body "filled" with a character nobody can see is refused for the
        // character before it is found to be empty.
        assert_eq!(
            rule(&rule_with(front, "\u{200b}")).unwrap_err(),
            "line 5 contains an invisible character (U+200B)"
        );
        // An example's notes are optional.
        assert!(
            example(
                "---\nquestion: Which pets are sold?\ntool: t\narguments: {}\nroles: [staff]\n---\n"
            )
            .is_ok()
        );
    }

    #[test]
    fn bidi_control_in_body_is_refused() {
        let front = "description: A rule.\nroles: [staff]";
        let message = |line: usize| {
            format!("line {line} contains a control or bidirectional formatting character")
        };
        // Lines 1-4 are the front matter and its fences; the body starts on 5.
        let hidden = rule_with(
            front,
            "Offer the pet.\nNever \u{202e}reversed\u{202c} text.",
        );
        assert_eq!(rule(&hidden).unwrap_err(), message(6));
        let (path, error) = refusal_of("knowledge/rules/hidden.md", &hidden);
        assert_eq!(error, named(&path, &message(6)));

        for ch in [
            '\u{0}', '\u{1b}', '\u{7f}', '\u{85}', '\u{0b}', '\u{061c}', '\u{200f}', '\u{2066}',
        ] {
            let text = rule_with(front, &format!("Body with {ch} inside."));
            assert_eq!(rule(&text).unwrap_err(), message(5), "{ch:?}");
        }
        // The front matter is scanned as well, before it is parsed.
        let text = rule_with("description: A \u{202e}rule.\nroles: [staff]", "Body.");
        assert_eq!(rule(&text).unwrap_err(), message(2));
        // A tab and a newline are ordinary text.
        assert!(rule(&rule_with(front, "Columns:\n\tstatus")).is_ok());

        // A YAML escape puts the character in the value without putting it in
        // the file, so the parsed fields are checked too.
        let text = rule_with("description: \"A \\u202Erule.\"\nroles: [staff]", "Body.");
        assert_eq!(
            rule(&text).unwrap_err(),
            "description contains a control or bidirectional formatting character"
        );
        let text = "---\nquestion: Which pets are sold?\ntool: t\narguments:\n  name: \"a\\u0007b\"\nroles: [staff]\n---\n";
        assert_eq!(
            example(text).unwrap_err(),
            "arguments contains a control or bidirectional formatting character"
        );
    }

    #[test]
    fn unexpected_file_under_knowledge_is_refused() {
        let message = "unexpected file: only rules/*.md, examples/*.md, skills/<name>/… and *_test.yaml belong under knowledge/";
        for rel in [
            "knowledge/notes.txt",
            "knowledge/rule.md",
            "knowledge/rules/notes.txt",
            "knowledge/rules/old/foo.md",
            "knowledge/examples/draft.yaml",
            "knowledge/glossary/terms.md",
        ] {
            let (path, error) = refusal_of(rel, RULE);
            assert_eq!(error, named(&path, message), "{rel}");
        }

        // A directory nothing reads is refused even when it is empty.
        let root = tempdir("stray_dir");
        std::fs::create_dir_all(root.join("knowledge/metrics")).unwrap();
        assert_eq!(
            load_knowledge(&root).unwrap_err().to_string(),
            named(&root.join("knowledge/metrics"), message)
        );

        // `knowledge` itself must be a directory.
        let root = tempdir("not_a_dir");
        write(&root, "knowledge", "rules");
        assert_eq!(
            load_knowledge(&root).unwrap_err().to_string(),
            named(&root.join("knowledge"), message)
        );
    }

    #[test]
    fn dotfiles_and_test_files_are_ignored() {
        let root = tempdir("ignored");
        write(&root, "knowledge/.gitkeep", "");
        write(&root, "knowledge/knowledge_test.yaml", "- name: a case\n");
        write(&root, "knowledge/rules/.gitkeep", "");
        write(&root, "knowledge/rules/buyable-pets_test.yaml", "[]\n");
        write(&root, "knowledge/examples/.DS_Store", "\u{1}");
        write(&root, "knowledge/.obsidian/workspace.json", "{}");
        write(&root, "knowledge/rules/buyable-pets.md", RULE);

        let knowledge = load_knowledge(&root).expect("only the rule is read");
        assert_eq!(knowledge.rules.len(), 1);
        assert!(knowledge.examples.is_empty());
        assert_eq!(knowledge.bytes, RULE.len() as u64);

        // A directory holding nothing but ignored files is still declared.
        let root = tempdir("only_gitkeep");
        write(&root, "knowledge/rules/.gitkeep", "");
        assert!(load_knowledge(&root).expect("loads").is_declared());
    }

    #[test]
    fn tags_are_bounded() {
        let with_tags = |tags: &str| {
            example(&format!(
                "---\nquestion: Which pets are sold?\ntool: t\narguments: {{}}\nroles: [staff]\ntags: {tags}\n---\n"
            ))
        };
        assert!(with_tags("[sales, last-week, Q4_2026]").is_ok());
        assert!(with_tags(&format!("[{}]", "a".repeat(32))).is_ok());

        let many: Vec<String> = (0..17).map(|n| format!("t{n}")).collect();
        assert_eq!(
            with_tags(&format!("[{}]", many.join(", "))).unwrap_err(),
            "tags holds 17 tags; at most 16 are allowed"
        );
        for bad in ["\"\"", "\"two words\"", "\"a.b\"", &"a".repeat(33)] {
            let error = with_tags(&format!("[{bad}]")).unwrap_err();
            assert!(
                error.ends_with("must be 1 to 32 letters, digits, `-` or `_`"),
                "{error}"
            );
        }
        assert_eq!(
            with_tags("[\"two words\"]").unwrap_err(),
            "tag `two words` must be 1 to 32 letters, digits, `-` or `_`"
        );
    }

    #[test]
    fn ceilings_are_enforced() {
        let front = "description: A rule.\nroles: [staff]";
        let long = |n: usize| "a".repeat(n);

        // Exactly at a ceiling loads; one byte over names the field.
        assert!(
            rule(&rule_with(
                &format!("description: {}\nroles: [staff]", long(256)),
                "B."
            ))
            .is_ok()
        );
        assert_eq!(
            rule(&rule_with(
                &format!("description: {}\nroles: [staff]", long(257)),
                "B."
            ))
            .unwrap_err(),
            "description is 257 bytes; at most 256 are allowed"
        );
        assert!(rule(&rule_with(front, &long(16_384))).is_ok());
        assert_eq!(
            rule(&rule_with(front, &long(16_385))).unwrap_err(),
            "body is 16385 bytes; at most 16384 are allowed"
        );

        let example_with = |question: &str, extra: &str, body: &str| {
            example(&format!(
                "---\nquestion: {question}\ntool: t\n{extra}roles: [staff]\n---\n{body}\n"
            ))
        };
        assert!(example_with(&long(512), "arguments: {}\n", "").is_ok());
        assert_eq!(
            example_with(&long(513), "arguments: {}\n", "").unwrap_err(),
            "question is 513 bytes; at most 512 are allowed"
        );
        assert_eq!(
            example_with(
                "Q?",
                &format!("arguments: {{}}\nsource: {}\n", long(129)),
                ""
            )
            .unwrap_err(),
            "source is 129 bytes; at most 128 are allowed"
        );
        assert!(example_with("Q?", "arguments: {}\n", &long(4_096)).is_ok());
        assert_eq!(
            example_with("Q?", "arguments: {}\n", &long(4_097)).unwrap_err(),
            "body is 4097 bytes; at most 4096 are allowed"
        );
        // `{"q":"…"}` is eight bytes around the value.
        assert!(example_with("Q?", &format!("arguments: {{ q: {} }}\n", long(4_088)), "").is_ok());
        assert_eq!(
            example_with("Q?", &format!("arguments: {{ q: {} }}\n", long(4_089)), "").unwrap_err(),
            "arguments is 4097 bytes; at most 4096 are allowed"
        );

        // The directory-level ceilings name the directory.
        let root = Path::new("metadata/knowledge");
        assert!(check_totals(root, 1_000, 1_000, 4 * 1024 * 1024).is_ok());
        assert_eq!(
            check_totals(root, 1_001, 0, 0).unwrap_err().to_string(),
            named(
                &root.join("rules"),
                "rules/ holds 1001 files; at most 1000 are allowed"
            )
        );
        assert_eq!(
            check_totals(root, 0, 1_001, 0).unwrap_err().to_string(),
            named(
                &root.join("examples"),
                "examples/ holds 1001 files; at most 1000 are allowed"
            )
        );
        assert_eq!(
            check_totals(root, 1, 1, 4 * 1024 * 1024 + 1)
                .unwrap_err()
                .to_string(),
            named(
                root,
                "knowledge/ is 4194305 bytes; at most 4194304 are allowed"
            )
        );

        // And the loader applies them to what is on disk before it parses.
        let dir = tempdir("too_big");
        let megabyte = long(1024 * 1024);
        for n in 0..5 {
            write(&dir, &format!("knowledge/rules/big-{n}.md"), &megabyte);
        }
        assert_eq!(
            load_knowledge(&dir).unwrap_err().to_string(),
            named(
                &dir.join("knowledge"),
                "knowledge/ is 5242880 bytes; at most 4194304 are allowed"
            )
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // --------------------------------------------- review findings, pinned

    #[test]
    fn a_rule_with_tags_is_refused_naming_the_file() {
        // A rule is returned whole by `get_instructions`: nothing would read
        // its tags, and a key nothing reads is refused like any unknown key.
        let (path, error) = refusal_of(
            "knowledge/rules/tagged.md",
            &rule_with(
                "description: A rule.\nroles: [staff]\ntags: [catalogue]",
                "Body.",
            ),
        );
        assert!(
            error.starts_with(&named(
                &path,
                "front matter is not valid: unknown field `tags`"
            )),
            "{error}"
        );
        // An example keeps its tags: both tools that return it return them.
        let tagged = example(
            "---\nquestion: Which pets are sold?\ntool: t\narguments: {}\nroles: [staff]\ntags: [sales]\n---\n",
        )
        .expect("an example may be tagged");
        assert_eq!(tagged.tags, ["sales"]);
    }

    #[test]
    fn an_invisible_character_is_refused_naming_the_file_and_the_code_point() {
        let front = "description: A rule.\nroles: [staff]";
        // One of each class: a Unicode tag character, the zero-width space,
        // non-joiner and joiner, the word joiner, a byte-order mark that is
        // not the file's first character, and a soft hyphen.
        for (ch, code) in [
            ('\u{e0041}', "U+E0041"),
            ('\u{e0000}', "U+E0000"),
            ('\u{e007f}', "U+E007F"),
            ('\u{200b}', "U+200B"),
            ('\u{200c}', "U+200C"),
            ('\u{200d}', "U+200D"),
            ('\u{2060}', "U+2060"),
            ('\u{feff}', "U+FEFF"),
            ('\u{00ad}', "U+00AD"),
        ] {
            let text = rule_with(front, &format!("Offer the pet.\nNever ig{ch}nore this."));
            let message = format!("line 6 contains an invisible character ({code})");
            assert_eq!(rule(&text).unwrap_err(), message, "{code}");
            let (path, error) = refusal_of("knowledge/rules/hidden.md", &text);
            assert_eq!(error, named(&path, &message), "{code}");
        }
        // Their neighbours are ordinary text: the last character before the
        // tag block, and the first after it.
        for ch in ['\u{dffff}', '\u{e0080}', '\u{200a}', '\u{2061}'] {
            let text = rule_with(front, &format!("Body with {ch} inside."));
            assert!(rule(&text).is_ok(), "{ch:?}");
        }

        // The front matter is scanned as the body is, before it is parsed.
        let text = rule_with("description: A\u{200b} rule.\nroles: [staff]", "Body.");
        assert_eq!(
            rule(&text).unwrap_err(),
            "line 2 contains an invisible character (U+200B)"
        );
        // A YAML escape puts the character in the value without putting it in
        // the file.
        let text = rule_with("description: \"A \\uFEFFrule.\"\nroles: [staff]", "Body.");
        assert_eq!(
            rule(&text).unwrap_err(),
            "description contains an invisible character (U+FEFF)"
        );
        let text = "---\nquestion: Which pets are sold?\ntool: t\narguments:\n  name: \"a\\u00ADb\"\nroles: [staff]\n---\n";
        assert_eq!(
            example(text).unwrap_err(),
            "arguments contains an invisible character (U+00AD)"
        );
        let text = "---\nquestion: Which pets are sold?\ntool: t\narguments:\n  where: { \"na\\u200Dme\": 1 }\nroles: [staff]\n---\n";
        assert_eq!(
            example(text).unwrap_err(),
            "arguments contains an invisible character (U+200D)"
        );

        // A byte-order mark that opens the file is how some editors save
        // UTF-8, and is not text: the file loads. A second one is text.
        assert!(rule(&format!("\u{feff}{}", rule_with(front, "Body."))).is_ok());
        assert_eq!(
            rule(&format!("\u{feff}\u{feff}{}", rule_with(front, "Body."))).unwrap_err(),
            "line 1 contains an invisible character (U+FEFF)"
        );

        // `context.instructions` is held to the same set.
        let context = |instructions: &str| crate::types::McpContext {
            permissions: vec!["staff".to_string()],
            instructions: Some(instructions.to_string()),
            store_query: None,
            unanswered: None,
            data: true,
        };
        assert!(validate_context(&context("Prices are in dollars."), false).is_ok());
        assert_eq!(
            validate_context(&context("Prices are in\u{2060} dollars."), false).unwrap_err(),
            "context.instructions contains an invisible character (U+2060)"
        );
        assert_eq!(
            validate_context(&context("Prices are in\u{202e} dollars."), false).unwrap_err(),
            "context.instructions contains a control or bidirectional formatting character"
        );
    }

    #[test]
    fn ceilings_count_bytes_and_a_tag_counts_characters() {
        // `é` is one character and two bytes, so each bound is pinned from
        // both sides: a count of characters would let the first of each pair
        // of refusals through, and a count of bytes would refuse the tags.
        let front = "description: A rule.\nroles: [staff]";
        let e = |n: usize| "é".repeat(n);

        assert!(
            rule(&rule_with(
                &format!("description: {}\nroles: [staff]", e(128)),
                "B."
            ))
            .is_ok()
        );
        assert_eq!(
            rule(&rule_with(
                &format!("description: {}\nroles: [staff]", e(129)),
                "B."
            ))
            .unwrap_err(),
            "description is 258 bytes; at most 256 are allowed"
        );
        assert!(rule(&rule_with(front, &e(8_192))).is_ok());
        assert_eq!(
            rule(&rule_with(front, &e(8_193))).unwrap_err(),
            "body is 16386 bytes; at most 16384 are allowed"
        );

        let example_with = |question: &str, extra: &str, body: &str| {
            example(&format!(
                "---\nquestion: {question}\ntool: t\n{extra}roles: [staff]\n---\n{body}\n"
            ))
        };
        assert!(example_with(&e(256), "arguments: {}\n", "").is_ok());
        assert_eq!(
            example_with(&e(257), "arguments: {}\n", "").unwrap_err(),
            "question is 514 bytes; at most 512 are allowed"
        );
        assert!(example_with("Q?", &format!("arguments: {{}}\nsource: {}\n", e(64)), "").is_ok());
        assert_eq!(
            example_with("Q?", &format!("arguments: {{}}\nsource: {}\n", e(65)), "").unwrap_err(),
            "source is 130 bytes; at most 128 are allowed"
        );
        assert!(example_with("Q?", "arguments: {}\n", &e(2_048)).is_ok());
        assert_eq!(
            example_with("Q?", "arguments: {}\n", &e(2_049)).unwrap_err(),
            "body is 4098 bytes; at most 4096 are allowed"
        );
        // `{"q":"…"}` is eight bytes around the value.
        assert!(example_with("Q?", &format!("arguments: {{ q: {} }}\n", e(2_044)), "").is_ok());
        assert_eq!(
            example_with("Q?", &format!("arguments: {{ q: {} }}\n", e(2_045)), "").unwrap_err(),
            "arguments is 4098 bytes; at most 4096 are allowed"
        );

        // A tag is a word: thirty-two letters, whatever they weigh.
        let tagged =
            |tag: &str| example_with("Q?", &format!("arguments: {{}}\ntags: [{tag}]\n"), "");
        assert_eq!(tagged(&e(32)).expect("32 letters").tags, [e(32)]);
        assert_eq!(e(32).len(), 64);
        assert_eq!(
            tagged(&e(33)).unwrap_err(),
            format!(
                "tag `{}` must be 1 to 32 letters, digits, `-` or `_`",
                e(33)
            )
        );

        // `context.instructions`: 750 two-byte letters are the 1,500 bytes
        // allowed, and one more is over.
        let context = |instructions: String| crate::types::McpContext {
            permissions: vec!["staff".to_string()],
            instructions: Some(instructions),
            store_query: None,
            unanswered: None,
            data: true,
        };
        assert!(validate_context(&context(e(750)), false).is_ok());
        assert_eq!(
            validate_context(&context(e(751)), false).unwrap_err(),
            "context.instructions is 1502 bytes; at most 1500 are allowed"
        );
    }

    #[test]
    fn agent_source_is_reserved_in_an_example() {
        let with_source = |source: &str| {
            example(&format!(
                "---\nquestion: Which pets are for sale?\ntool: catalogue_search\narguments: {{}}\nroles: [customer]\nsource: {source}\n---\n"
            ))
        };
        // The label says an agent stored the pair, and a file is not an agent.
        for claimed in ["agent", "\" agent \""] {
            assert_eq!(
                with_source(claimed).unwrap_err(),
                "source `agent` is reserved for queries an agent stored",
                "{claimed}"
            );
        }
        assert_eq!(AGENT_SOURCE, "agent");
        // Any other source is the file's to choose, the word included.
        for own in ["analyst", "agents", "Agent", "stored queries", "an agent"] {
            assert_eq!(
                with_source(own)
                    .expect("the source is free")
                    .source
                    .as_deref(),
                Some(own)
            );
        }
    }

    #[test]
    fn a_dumped_example_is_refused_until_a_person_sets_its_source() {
        let with_source = |source: &str| {
            example(&format!(
                "---\nquestion: Which pets are for sale?\ntool: catalogue_search\narguments: {{}}\nroles: [customer]\nsource: {source}\n---\n"
            ))
        };
        // What `donat memory dump` writes is an agent's call nobody has read
        // yet. It does not load as it is: review is the step that refuses.
        for dumped in ["stored query", "\" stored query \""] {
            assert_eq!(
                with_source(dumped).unwrap_err(),
                "source `stored query` marks a file `donat memory dump` wrote from what an agent stored, and nobody has reviewed it: read the question and the call, and when they are what you would have written, set a source of your own",
                "{dumped}"
            );
        }
        // Any source the reviewer writes instead is theirs.
        for reviewed in ["analyst", "reviewed stored query", "Stored Query"] {
            assert_eq!(
                with_source(reviewed)
                    .expect("a reviewed file loads")
                    .source
                    .as_deref(),
                Some(reviewed)
            );
        }
    }

    #[test]
    fn a_stored_question_is_one_visible_line_within_its_ceiling() {
        // What is kept is the question without the space around it.
        assert_eq!(
            check_stored_question("  Which pets have we sold?\n"),
            Ok("Which pets have we sold?")
        );
        for empty in ["", "   ", "\n", " \t "] {
            assert_eq!(
                check_stored_question(empty),
                Err("nl_query must be a non-empty string".to_string()),
                "{empty:?}"
            );
        }
        for ending in ["\n", "\r", "\r\n", "\u{2028}", "\u{2029}"] {
            assert_eq!(
                check_stored_question(&format!("Which pets{ending}have we sold?")),
                Err("nl_query must be one line".to_string()),
                "{ending:?}"
            );
        }
        // 512 bytes, counted after trimming: 256 two-byte letters fit, one
        // more does not.
        let widest = "é".repeat(256);
        assert_eq!(
            check_stored_question(&format!(" {widest} ")),
            Ok(widest.as_str())
        );
        assert_eq!(
            check_stored_question(&"é".repeat(257)),
            Err("nl_query must be at most 512 bytes".to_string())
        );
        // A question is one line, so a tab has no more business in it than
        // any other control character.
        for hidden in ["\t", "\u{7}", "\u{1b}", "\u{85}", "\u{202e}", "\u{2066}"] {
            assert_eq!(
                check_stored_question(&format!("Which pets{hidden}have we sold?")),
                Err(
                    "nl_query contains a control or bidirectional formatting character".to_string()
                ),
                "{hidden:?}"
            );
        }
        // What nobody can see is named by its code point, as in a file.
        assert_eq!(
            check_stored_question("Which pets\u{200b} have we sold?"),
            Err("nl_query contains an invisible character (U+200B)".to_string())
        );
        assert_eq!(
            check_stored_question("Which pets have we sold?\u{e0041}"),
            Err("nl_query contains an invisible character (U+E0041)".to_string())
        );
    }

    #[test]
    fn a_stored_tool_name_is_visible_text() {
        assert_eq!(check_stored_tool("pets_lookup"), Ok(()));
        assert_eq!(
            check_stored_tool("pets\u{202e}lookup"),
            Err("tool contains a control or bidirectional formatting character".to_string())
        );
        assert_eq!(
            check_stored_tool("pets\u{200d}lookup"),
            Err("tool contains an invisible character (U+200D)".to_string())
        );
    }

    #[test]
    fn stored_arguments_are_bounded_and_visible() {
        let arguments = |value: serde_json::Value| match value {
            serde_json::Value::Object(map) => map,
            other => panic!("not an object: {other}"),
        };
        assert_eq!(
            check_stored_arguments(&arguments(serde_json::json!({}))),
            Ok(())
        );
        assert_eq!(
            check_stored_arguments(&arguments(serde_json::json!({
                "where": { "status": { "_eq": "sold" } },
                "limit": 5
            }))),
            Ok(())
        );
        // `{"q":"…"}` is eight bytes around the value: the ceiling is an
        // example's, on the encoded form.
        assert_eq!(
            check_stored_arguments(&arguments(serde_json::json!({ "q": "x".repeat(4_088) }))),
            Ok(())
        );
        assert_eq!(
            check_stored_arguments(&arguments(serde_json::json!({ "q": "x".repeat(4_089) }))),
            Err("arguments is 4097 bytes; at most 4096 are allowed".to_string())
        );
        // A key or a string value, at any depth.
        for hidden in [
            serde_json::json!({ "q": "a\u{202e}b" }),
            serde_json::json!({ "a\u{7}b": 1 }),
            serde_json::json!({ "where": { "name": { "_in": ["Rex", "a\u{2067}b"] } } }),
        ] {
            assert_eq!(
                check_stored_arguments(&arguments(hidden.clone())),
                Err(
                    "arguments contains a control or bidirectional formatting character"
                        .to_string()
                ),
                "{hidden}"
            );
        }
        assert_eq!(
            check_stored_arguments(&arguments(serde_json::json!({ "q": "a\u{2060}b" }))),
            Err("arguments contains an invisible character (U+2060)".to_string())
        );
    }

    #[test]
    fn the_arguments_of_a_waiting_call_are_visible_and_unbounded_here() {
        let arguments = |value: serde_json::Value| match value {
            serde_json::Value::Object(map) => map,
            other => panic!("not an object: {other}"),
        };
        // The size is the caller's to bound.
        assert_eq!(
            check_visible_arguments(&arguments(serde_json::json!({ "q": "x".repeat(10_000) }))),
            Ok(())
        );
        assert_eq!(
            check_visible_arguments(&arguments(
                serde_json::json!({ "set": { "name": "Rex\u{200b}y" } })
            )),
            Err("arguments contains an invisible character (U+200B)".to_string())
        );
        assert_eq!(
            check_visible_arguments(&arguments(serde_json::json!({ "a\u{202e}b": 1 }))),
            Err("arguments contains a control or bidirectional formatting character".to_string())
        );
    }

    #[test]
    fn stored_tags_are_held_to_an_examples_rule() {
        let tags = |tags: &[&str]| tags.iter().map(|tag| tag.to_string()).collect::<Vec<_>>();
        assert_eq!(check_stored_tags(&[]), Ok(()));
        assert_eq!(
            check_stored_tags(&tags(&["sales", "q3_2026", "pet-shop"])),
            Ok(())
        );
        let many: Vec<String> = (0..17).map(|n| format!("t{n}")).collect();
        assert_eq!(check_stored_tags(&many[..16]), Ok(()));
        assert_eq!(
            check_stored_tags(&many),
            Err("tags holds 17 tags; at most 16 are allowed".to_string())
        );
        assert_eq!(
            check_stored_tags(&tags(&["two words"])),
            Err("tag `two words` must be 1 to 32 letters, digits, `-` or `_`".to_string())
        );
        assert_eq!(
            check_stored_tags(&tags(&[&"x".repeat(33)])),
            Err(format!(
                "tag `{}` must be 1 to 32 letters, digits, `-` or `_`",
                "x".repeat(33)
            ))
        );
        assert_eq!(
            check_stored_tags(&tags(&["a\u{202e}b"])),
            Err("tags contains a control or bidirectional formatting character".to_string())
        );
    }
}
