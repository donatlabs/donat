//! What each role is told about the deployment: its published view.
//!
//! `context:` in `mcp.yaml` publishes the engine's context tools, and the
//! files under `knowledge/` are what they serve. Both are answered per role,
//! and for a role the answer covers the **published surface**, never the
//! role's whole schema: the tools `mcp.yaml` publishes to it, the tables those
//! tools touch, and of those tables only the columns the role may use. A table
//! the role may select but no published tool touches is absent, so the context
//! tools disclose nothing that listing and calling the published tools would
//! not.
//!
//! [`compile`] computes that view for every role the context is published to,
//! once, when an engine snapshot is built, and proves the knowledge against
//! it: every table and column a rule applies to is in the view of every role
//! the rule names, every worked example is a call its tool accepts for every
//! role it names, and the rules one role may read fit in one answer. A
//! deployment that fails any of these does not start, and `donat validate`
//! says why. So a file is never silently withheld from a role it names.
//!
//! The five context tools ([`tools`]) answer from that view and from nothing
//! else. They run no query and read no row: what a role is told was decided
//! when the engine snapshot was built.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use donat_catalog::Catalog;
use donat_metadata::{
    KnowledgeExample, KnowledgeRule, McpTableOperationKind, Metadata, QualifiedTable,
    knowledge::split_column,
};

use reach::{TableRef, Tables};
use schema_text::Schema;

mod examples;
mod reach;
mod schema_text;
mod search;
mod tools;

pub(crate) use tools::{call, tool_defs};

/// The most `get_instructions` returns: the rules one role may read, rendered.
pub(crate) const MAX_INSTRUCTIONS_BYTES: usize = 262_144;

/// The published view of every role the context tools are published to.
///
/// Empty when `mcp.yaml` has no `context:` section. A role without a view is
/// one `context.permissions` does not admit, or one nothing in the deployment
/// declares: it is listed no context tool and may call none.
#[derive(Debug, Default)]
pub(crate) struct ContextCatalog {
    views: BTreeMap<String, RoleView>,
    /// What `initialize` tells every client, authenticated or not, when the
    /// deployment has a `context:` section: how to use the context tools, and
    /// whatever the deployment added.
    instructions: Option<String>,
}

impl ContextCatalog {
    /// Whether `mcp.yaml` has a `context:` section: the context tools exist.
    /// Whether one role may call them is [`view`](Self::view).
    pub(crate) fn is_published(&self) -> bool {
        self.instructions.is_some()
    }

    /// The `instructions` of the `initialize` result, when the context tools
    /// exist.
    pub(crate) fn initialize_instructions(&self) -> Option<&str> {
        self.instructions.as_deref()
    }

    /// The view of `role`, when the context tools are published to it.
    pub(crate) fn view(&self, role: &str) -> Option<&RoleView> {
        self.views.get(role)
    }

    /// Every view, in role order.
    #[cfg(test)]
    pub(crate) fn views(&self) -> impl Iterator<Item = &RoleView> {
        self.views.values()
    }
}

/// What one role is told: the tools published to it, the tables and columns
/// those tools let it use, and the knowledge it may read.
#[derive(Debug)]
pub(crate) struct RoleView {
    pub(crate) role: String,
    /// The business tools `mcp.yaml` publishes to the role, in the order it
    /// lists them: `tools` first, then `table_tools`.
    pub(crate) tools: Vec<String>,
    /// The tables those tools touch, by the name an agent sees.
    pub(crate) tables: BTreeMap<String, ViewTable>,
    /// The rules the role may read, as indexes into `Metadata.knowledge.rules`,
    /// in id order.
    pub(crate) rules: Vec<usize>,
    /// The worked examples the role may read, as indexes into
    /// `Metadata.knowledge.examples`, in id order.
    pub(crate) examples: Vec<usize>,
    /// What `get_instructions` answers this role: every rule in `rules`,
    /// rendered and joined. Empty when the role may read no rule.
    pub(crate) instructions: String,
    /// The tables of the view and the relationships between them, as the
    /// schema text names them.
    pub(crate) schema: Schema,
    /// What `describe_schema` answers this role: `schema`, in words. Empty
    /// when no tool published to the role touches a table.
    pub(crate) schema_text: String,
}

impl RoleView {
    /// The rules the role may read, in id order.
    pub(crate) fn rules<'a>(
        &'a self,
        metadata: &'a Metadata,
    ) -> impl Iterator<Item = &'a KnowledgeRule> {
        self.rules
            .iter()
            .filter_map(|index| metadata.knowledge.rules.get(*index))
    }

    /// The worked examples the role may read, in id order.
    pub(crate) fn examples<'a>(
        &'a self,
        metadata: &'a Metadata,
    ) -> impl Iterator<Item = &'a KnowledgeExample> {
        self.examples
            .iter()
            .filter_map(|index| metadata.knowledge.examples.get(*index))
    }
}

/// One table of a role's view.
#[derive(Debug)]
pub(crate) struct ViewTable {
    /// The name an agent sees: `custom_name`, or the default base name.
    pub(crate) name: String,
    /// The source that tracks the table, and its name there. Together they
    /// find the metadata entry and the catalog table a description is
    /// rendered from.
    pub(crate) source: String,
    pub(crate) table: QualifiedTable,
    /// The columns the role may use through the tools published to it, by
    /// catalog name, in catalog order.
    pub(crate) columns: Vec<ViewColumn>,
    /// Whether the table's columns were read from its database. Always true in
    /// a serving engine. `donat validate` introspects one database, and for a
    /// table of any other source it knows only what the metadata names: the
    /// columns of a `columns: "*"` permission cannot be listed, and no column
    /// check is made against such a table.
    pub(crate) introspected: bool,
}

impl ViewTable {
    /// Whether the role may use `column` through a tool published to it.
    pub(crate) fn has_column(&self, column: &str) -> bool {
        !self.introspected || self.columns.iter().any(|c| c.name == column)
    }
}

/// One column of a role's view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ViewColumn {
    /// The catalog column name.
    pub(crate) name: String,
    /// The role may write the column and may not read it.
    pub(crate) write_only: bool,
}

/// Compute every role's published view and prove the knowledge against it.
///
/// Returns every problem at once, each a sentence that names the knowledge
/// file by its id and, where one role is the reason, the role. Without a
/// `context:` section there is nothing to serve and nothing to prove.
pub(crate) fn compile(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
) -> Result<ContextCatalog, Vec<String>> {
    let Some(context) = &metadata.mcp.context else {
        return Ok(ContextCatalog::default());
    };
    let surface = Surface::new(metadata, catalogs);
    let mut views: BTreeMap<String, RoleView> = donat_metadata::declared_roles(metadata)
        .into_iter()
        .filter(|role| {
            super::mcp_role_allowed(&context.permissions, &metadata.inherited_roles, role)
        })
        .map(|role| {
            let view = surface.view(&role);
            (role, view)
        })
        .collect();

    let mut problems = Vec::new();
    let knowledge = &metadata.knowledge;
    for (index, rule) in knowledge.rules.iter().enumerate() {
        surface.check_rule(rule, &views, &mut problems);
        for view in views.values_mut() {
            if surface.serves_rule(rule, view) {
                view.rules.push(index);
            }
        }
    }
    for (index, example) in knowledge.examples.iter().enumerate() {
        examples::prove(metadata, catalogs, example, &mut problems);
        for view in views.values_mut() {
            if surface.admits(&example.roles, &view.role) && view.tools.contains(&example.tool) {
                view.examples.push(index);
            }
        }
    }
    for view in views.values_mut() {
        view.instructions = render_instructions(view.rules(metadata));
        let bytes = view.instructions.len();
        if bytes > MAX_INSTRUCTIONS_BYTES {
            problems.push(format!(
                "the rules role `{}` may read are {bytes} bytes; get_instructions returns at most {MAX_INSTRUCTIONS_BYTES}",
                view.role
            ));
        }
    }

    if problems.is_empty() {
        Ok(ContextCatalog {
            views,
            instructions: Some(tools::initialize_instructions(context)),
        })
    } else {
        Err(problems)
    }
}

/// The rules of one view as `get_instructions` returns them: each under a
/// heading that names its file, then its description, then its body, with one
/// blank line between rules.
fn render_instructions<'a>(rules: impl Iterator<Item = &'a KnowledgeRule>) -> String {
    rules
        .map(|rule| {
            let stem = rule.id.strip_prefix("rule:").unwrap_or(&rule.id);
            format!(
                "## rules/{stem}.md\n\n{}\n\n{}",
                rule.description, rule.body
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// What `mcp.yaml` publishes, before any role is asked about: every business
/// tool, who it is published to, and what it touches.
struct Surface<'a> {
    metadata: &'a Metadata,
    catalogs: &'a HashMap<String, Catalog>,
    tables: Tables<'a>,
    tools: Vec<PublishedTool<'a>>,
}

struct PublishedTool<'a> {
    name: &'a str,
    permissions: &'a [String],
    touches: Vec<(TableRef, Touch)>,
}

/// How a published tool touches a table.
enum Touch {
    /// A table tool: the operation it runs on its table.
    Operation(McpTableOperationKind),
    /// A saved query: the catalog columns its selection names on the table.
    Selection(BTreeSet<String>),
}

/// The columns of one table a role may use, while the tools published to the
/// role are still being read.
struct Draft {
    table: TableRef,
    /// The role's selectable columns, or nothing when they cannot be listed.
    selectable: Option<BTreeSet<String>>,
    read: BTreeSet<String>,
    write: BTreeSet<String>,
}

impl<'a> Surface<'a> {
    fn new(metadata: &'a Metadata, catalogs: &'a HashMap<String, Catalog>) -> Self {
        let tables = Tables::new(metadata, catalogs);
        let mut tools = Vec::new();
        for tool in &metadata.mcp.tools {
            // An action touches no table: it is described by its arguments
            // and its output type.
            let touches = tool
                .source
                .saved_query
                .as_ref()
                .and_then(|source| super::saved_query_text(metadata, source))
                .map(|query| {
                    reach::saved_query_reach(&tables, query)
                        .into_iter()
                        .map(|(table, columns)| (table, Touch::Selection(columns)))
                        .collect()
                })
                .unwrap_or_default();
            tools.push(PublishedTool {
                name: &tool.name,
                permissions: &tool.permissions,
                touches,
            });
        }
        for table_tool in &metadata.mcp.table_tools {
            let table = tables.by_qualified_name(&table_tool.table);
            for operation in &table_tool.operations {
                tools.push(PublishedTool {
                    name: &operation.name,
                    permissions: &operation.permissions,
                    touches: table
                        .map(|table| (table, Touch::Operation(operation.operation)))
                        .into_iter()
                        .collect(),
                });
            }
        }
        Self {
            metadata,
            catalogs,
            tables,
            tools,
        }
    }

    /// Whether a role list admits `role`, by the rule a published tool's
    /// `permissions` are read by.
    fn admits(&self, permissions: &[String], role: &str) -> bool {
        super::mcp_role_allowed(permissions, &self.metadata.inherited_roles, role)
    }

    /// The tools published to `role` and what they let it use. The knowledge
    /// the role may read is filled in by [`compile`].
    fn view(&self, role: &str) -> RoleView {
        let mut tools = Vec::new();
        let mut drafts: BTreeMap<String, Draft> = BTreeMap::new();
        for tool in &self.tools {
            if !self.admits(tool.permissions, role) {
                continue;
            }
            tools.push(tool.name.to_string());
            for (table, touch) in &tool.touches {
                self.touch(role, *table, touch, &mut drafts);
            }
        }
        let tables: BTreeMap<String, ViewTable> = drafts
            .into_iter()
            .map(|(name, draft)| {
                let table = self.view_table(&name, draft);
                (name, table)
            })
            .collect();
        let schema = schema_text::build(&self.tables, &tables);
        let schema_text = schema_text::describe_schema(&schema);
        RoleView {
            role: role.to_string(),
            tools,
            tables,
            rules: Vec::new(),
            examples: Vec::new(),
            instructions: String::new(),
            schema,
            schema_text,
        }
    }

    /// Add what one tool lets `role` use on one table.
    fn touch(
        &self,
        role: &str,
        table: TableRef,
        touch: &Touch,
        drafts: &mut BTreeMap<String, Draft>,
    ) {
        let entry = self.tables.entry(table);
        let base = donat_schema::table_base_name(entry);
        // Two tables may go by one name; a call that names it reaches the
        // first, so the first is the one described.
        if self.tables.by_base_name(&base) != Some(table) {
            return;
        }
        // An agent session is never a backend request, so a `backend_only`
        // insert permission grants it nothing.
        let access = super::entry_ctx(
            self.metadata,
            self.catalogs,
            self.tables.source(table),
            entry,
            role,
            false,
        );
        // A table the role holds no permission on is not the role's to hear
        // of, whatever was published to it: the tool can only refuse.
        if !(access.can_select || access.can_insert || access.can_update || access.can_delete) {
            return;
        }
        let set = |columns: &Option<Vec<String>>| -> Option<BTreeSet<String>> {
            columns
                .as_ref()
                .map(|columns| columns.iter().cloned().collect())
        };
        let selectable = set(&access.selectable_cols);
        let draft = drafts.entry(base).or_insert_with(|| Draft {
            table,
            selectable: selectable.clone(),
            read: BTreeSet::new(),
            write: BTreeSet::new(),
        });
        match touch {
            Touch::Operation(operation) => {
                // `where`, `order_by`, `columns` and `returning` may name any
                // column the role selects.
                if matches!(
                    operation,
                    McpTableOperationKind::Query
                        | McpTableOperationKind::Update
                        | McpTableOperationKind::Delete
                ) {
                    draft.read.extend(selectable.iter().flatten().cloned());
                }
                // What a role writes it need not be able to read.
                let written = match operation {
                    McpTableOperationKind::Insert => set(&access.insertable_cols),
                    McpTableOperationKind::Update => set(&access.updatable_cols),
                    McpTableOperationKind::Query | McpTableOperationKind::Delete => None,
                };
                draft.write.extend(written.into_iter().flatten());
            }
            Touch::Selection(named) => match &selectable {
                Some(selectable) => draft.read.extend(named.intersection(selectable).cloned()),
                // The role selects every column and they cannot be listed:
                // what the query names is all that is known.
                None => draft.read.extend(named.iter().cloned()),
            },
        }
    }

    fn view_table(&self, name: &str, draft: Draft) -> ViewTable {
        let entry = self.tables.entry(draft.table);
        let column = |column: &str| ViewColumn {
            name: column.to_string(),
            write_only: draft.write.contains(column)
                && draft
                    .selectable
                    .as_ref()
                    .is_some_and(|selectable| !selectable.contains(column)),
        };
        let used = |column: &str| draft.read.contains(column) || draft.write.contains(column);
        let catalog = self.tables.catalog_columns(draft.table);
        let columns = match &catalog {
            Some(catalog) => catalog
                .iter()
                .filter(|name| used(name))
                .map(|name| column(name))
                .collect(),
            None => draft
                .read
                .union(&draft.write)
                .map(|name| column(name))
                .collect(),
        };
        ViewTable {
            name: name.to_string(),
            source: self.tables.source(draft.table).name.clone(),
            table: entry.table.clone(),
            columns,
            introspected: catalog.is_some(),
        }
    }

    /// Whether `rule` is in `view`: the role is one the rule admits, and
    /// everything the rule applies to is in the role's view. All of it, not
    /// any of it — a rule served because one of its references is visible
    /// would name the others.
    fn serves_rule(&self, rule: &KnowledgeRule, view: &RoleView) -> bool {
        self.admits(&rule.roles, &view.role)
            && rule
                .applies_to
                .tools
                .iter()
                .all(|tool| view.tools.contains(tool))
            && rule
                .applies_to
                .tables
                .iter()
                .all(|table| view.tables.contains_key(table))
            && rule.applies_to.columns.iter().all(|entry| {
                split_column(entry).is_some_and(|(table, column)| {
                    view.tables
                        .get(table)
                        .is_some_and(|table| table.has_column(column))
                })
            })
    }

    /// Refuse a rule that names a role it could not be served to: one of the
    /// tables or columns it applies to is outside that role's view.
    ///
    /// Whether the tools it applies to are published to each role needs no
    /// database, and the metadata loader has refused that already.
    fn check_rule(
        &self,
        rule: &KnowledgeRule,
        views: &BTreeMap<String, RoleView>,
        problems: &mut Vec<String>,
    ) {
        let id = &rule.id;
        // A role named twice is one role. A named role without a view is one
        // the loader refuses; metadata built in code may still carry it.
        let named: Vec<&RoleView> = rule
            .roles
            .iter()
            .enumerate()
            .filter(|(index, role)| !rule.roles[..*index].contains(role))
            .filter_map(|(_, role)| views.get(role))
            .collect();
        for table in &rule.applies_to.tables {
            for view in &named {
                if !view.tables.contains_key(table) {
                    problems.push(format!(
                        "{id}: applies_to.tables names `{table}`, which role `{}` cannot reach through any tool published to it",
                        view.role
                    ));
                }
            }
        }
        for entry in &rule.applies_to.columns {
            let Some((table, column)) = split_column(entry) else {
                continue;
            };
            let exists = self
                .tables
                .by_base_name(table)
                .and_then(|table| self.tables.catalog_columns(table))
                .map(|columns| columns.contains(&column));
            if exists == Some(false) {
                problems.push(format!(
                    "{id}: applies_to.columns names `{table}.{column}`, which is not a column of `{table}`"
                ));
                continue;
            }
            for view in &named {
                let visible = view
                    .tables
                    .get(table)
                    .is_some_and(|table| table.has_column(column));
                if !visible {
                    problems.push(format!(
                        "{id}: applies_to.columns names `{table}.{column}`, which role `{}` cannot see through any tool published to it",
                        view.role
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
