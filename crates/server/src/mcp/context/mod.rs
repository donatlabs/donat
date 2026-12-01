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
//! A tool puts a table in the view only when the role holds the permission
//! the tool needs there — select for a selection, insert, update or delete
//! for a write — because a tool that can only refuse describes nothing.
//!
//! [`compile`] computes that view for every role the context is published to,
//! once, when an engine snapshot is built, and proves the knowledge against
//! it: every table and column a rule applies to is in the view of every role
//! the rule names, every worked example is a call its tool accepts for every
//! role it names, and each answer that grows with the deployment — a role's
//! rules, its schema text, the list of its examples — can be sent. A
//! deployment that fails any of these does not start, and `donat validate`
//! says why. So a file is never silently withheld from a role it names. A
//! role a file does not name and merely admits — an inherited role over a
//! named one — is served an example only when the call is one its tool
//! accepts from that role too.
//!
//! The five context tools ([`tools`]) answer from that view and from nothing
//! else. They run no query and read no row: what a role is told was decided
//! when the engine snapshot was built, down to the words each example and
//! each schema item is searched by.
//!
//! A sixth tool writes. `context.store_query` names the roles whose agents
//! may store a question with the published tool call that answered it
//! ([`memory`]); what that call needs — who may store, and the one statement
//! that keeps a pair — is compiled here with the views it is checked against.
//! For such a role, and for no other, the two tools that return worked
//! examples also read: one statement for the caller's own stored pairs, each
//! proven against the caller's view again before it is ranked or listed
//! beside what the deployment declared.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use donat_catalog::Catalog;
#[cfg(test)]
use donat_metadata::KnowledgeExample;
use donat_metadata::{
    KnowledgeRule, McpTableOperationKind, Metadata, QualifiedTable, knowledge::split_column,
};

use reach::{TableRef, Tables};
use schema_text::IndexedItem;
use tools::StoredExample;

mod cubes;
mod examples;
pub(crate) mod facts;
mod memory;
mod reach;
mod schema_text;
mod search;
pub(crate) mod skills;
mod tools;

pub(crate) use examples::prove_call;
pub(crate) use memory::{
    call as call_memory, remove_expired as remove_expired_stored_queries, remove_expired_facts,
    store_problem, store_query_def, stores,
};
pub use memory::{spawn as spawn_stored_query_sweep, unauthorized_store_role};
pub(crate) use schema_text::one_line;
pub(crate) use tools::{call, tool_defs};
// The envelope of a result that is deploy-time text: the metric tools that
// read no row answer in it too.
pub(in crate::mcp) use tools::tool_result;

/// The most `get_instructions` returns: the rules one role may read, rendered.
pub(crate) const MAX_INSTRUCTIONS_BYTES: usize = 262_144;

/// The most any tool result is, as it is sent. Three answers have no bound of
/// their own — a role's rules, its schema text and the list of its worked
/// examples grow with what a deployment declares — and each is measured
/// against this when the engine compiles its state, both copies of it: a
/// role whose answer is over would have a tool that can only fail.
const MAX_RESULT_BYTES: usize = super::MCP_MAX_TOOL_RESULT_BYTES;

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
    /// Every worked example of the deployment as the tools return it, in the
    /// order of `Metadata.knowledge.examples`: a view names its own by index.
    examples: Vec<StoredExample>,
    /// Whether the deployment publishes the metric tools, so that a schema
    /// item may be a cube or one of its members.
    cubes: bool,
    /// What `store_query` needs, when `context.store_query` lets a role store
    /// and the store source's database was read.
    store: Option<memory::StoreConfig>,
}

impl ContextCatalog {
    /// What a `store_query` call runs against, when the deployment lets any
    /// role store.
    pub(crate) fn store(&self) -> Option<&memory::StoreConfig> {
        self.store.as_ref()
    }

    /// Whether `context.store_query` gives `role` the write tool: it has a
    /// view, and the block's role list admits it.
    pub(crate) fn may_store(&self, role: &str) -> bool {
        self.store.as_ref().is_some_and(|store| store.admits(role))
    }

    /// Whether `mcp.yaml` has a `context:` section: the context tools exist.
    /// Whether one role may call them is [`view`](Self::view).
    pub(crate) fn is_published(&self) -> bool {
        self.instructions.is_some()
    }

    /// The kinds a schema item of this deployment can be: what `get_context`
    /// accepts as an `item_type`, and lists when it refuses one.
    pub(crate) fn item_types(&self) -> &'static [&'static str] {
        schema_text::ItemType::names(self.cubes)
    }

    /// The `instructions` of the `initialize` result, when the context tools
    /// exist.
    pub(crate) fn initialize_instructions(&self) -> Option<&str> {
        self.instructions.as_deref()
    }

    /// Whether any role is served a skill: the deployment declares the
    /// Skills extension.
    pub(crate) fn serves_skills(&self) -> bool {
        self.views.values().any(|view| !view.skills.is_empty())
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
    /// The skills the role is served, as indexes into
    /// `Metadata.knowledge.skills`, in name order (spec 016).
    pub(crate) skills: Vec<usize>,
    /// What `get_instructions` answers this role: every rule in `rules`,
    /// rendered and joined. Empty when the role may read no rule.
    pub(crate) instructions: String,
    /// What `describe_schema` answers this role: the tables of the view and
    /// the relationships between them, in words. Empty when no tool published
    /// to the role touches a table.
    pub(crate) schema_text: String,
    /// Whether that text is short enough for `get_context` to serve whole.
    pub(crate) schema_whole: bool,
    /// The same schema as one sentence per model, column and relationship,
    /// each with the words it is found by: what `get_context` searches when
    /// the text is not served whole.
    pub(crate) schema_items: Vec<IndexedItem>,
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
    #[cfg(test)]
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
    /// Whether the role holds a select permission on the table. A table may
    /// be in the view for writing only, and a relationship is a thing a role
    /// reads through.
    pub(crate) may_select: bool,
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
        // A role the file names is proven, and a refusal stops the boot. A
        // role that is merely admitted — an inherited role over a named one —
        // was never promised the example: it is served it only when the call
        // is one the tool accepts from that role too, and is otherwise not
        // shown a call it would be refused.
        examples::prove(metadata, catalogs, example, &mut problems);
        for view in views.values_mut() {
            if surface.admits(&example.roles, &view.role)
                && (view.tools.contains(&example.tool) || examples::asks_a_cube(example))
                && examples::admissible(metadata, catalogs, example, &view.role)
            {
                view.examples.push(index);
            }
        }
    }
    for (index, skill) in knowledge.skills.iter().enumerate() {
        // A role the skill names was proven at load: every tool it names is
        // published to it. A role merely admitted through inheritance is
        // served the skill only when that holds for it too.
        for view in views.values_mut() {
            if skills::serves(metadata, view, skill, |roles, role| {
                surface.admits(roles, role)
            }) {
                view.skills.push(index);
            }
        }
    }
    let examples: Vec<StoredExample> = knowledge.examples.iter().map(StoredExample::new).collect();
    for view in views.values_mut() {
        // A deployment whose tools are the whole contract describes none of
        // the tables behind them (`context.data: false`). What the role's
        // tools reach is still worked out above: examples and rules are
        // proven against it all the same.
        if !context.data {
            view.schema_text = String::new();
            view.schema_items.clear();
            view.schema_whole = true;
        }
        view.instructions = render_instructions(view.rules(metadata));
        let role = &view.role;
        // What is asked of each answer that grows with the deployment is
        // whether it can be sent at all. A text within a bound of its own may
        // still not fit: every quote and line break in it is sent as two
        // bytes, and then again as three or four.
        let bytes = view.instructions.len();
        let sent = tools::sent_bytes(tools::instructions_result(view));
        if bytes > MAX_INSTRUCTIONS_BYTES {
            problems.push(format!(
                "the rules role `{role}` may read are {bytes} bytes; get_instructions returns at most {MAX_INSTRUCTIONS_BYTES}"
            ));
        } else if sent > MAX_RESULT_BYTES {
            problems.push(format!(
                "the rules role `{role}` may read are {sent} bytes as get_instructions sends them; a tool result is at most {MAX_RESULT_BYTES}"
            ));
        }
        let sent = tools::sent_bytes(tools::schema_result(view));
        if sent > MAX_RESULT_BYTES {
            problems.push(format!(
                "the schema role `{role}` is told is {sent} bytes as describe_schema sends it; a tool result is at most {MAX_RESULT_BYTES}"
            ));
        }
        let sent = tools::sent_bytes(tools::stored_queries_result(
            &examples,
            view,
            &[],
            None,
            usize::MAX,
        ));
        if sent > MAX_RESULT_BYTES {
            problems.push(format!(
                "the worked examples role `{role}` may read are {sent} bytes as list_stored_queries sends them; a tool result is at most {MAX_RESULT_BYTES}"
            ));
        }
    }

    let store = match memory::StoreConfig::compile(metadata, catalogs, views.keys()) {
        Ok(store) => store,
        Err(problem) => {
            problems.push(problem);
            None
        }
    };

    if problems.is_empty() {
        Ok(ContextCatalog {
            views,
            instructions: Some(tools::initialize_instructions(
                context,
                metadata.mcp.metrics.is_some(),
            )),
            examples,
            cubes: metadata.mcp.metrics.is_some(),
            store,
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
    touches: Vec<Touch>,
}

/// How a published tool touches the tables it works on.
enum Touch {
    /// A table tool: the operation it runs on its table.
    Operation(TableRef, McpTableOperationKind),
    /// One root field of a saved query: what it writes, and what it selects
    /// on its own table and on every table it follows a relationship to.
    Root(reach::Root),
}

/// The columns of one table a role may use, while the tools published to the
/// role are still being read.
struct Draft {
    table: TableRef,
    /// Whether the role holds a select permission on the table.
    may_select: bool,
    /// The role's selectable columns, or nothing when they cannot be listed.
    selectable: Option<BTreeSet<String>>,
    read: BTreeSet<String>,
    write: BTreeSet<String>,
}

/// What one role may do on one table, as a published tool's call would find
/// it.
struct Access {
    table: TableRef,
    /// The name an agent sees the table under.
    base: String,
    ctx: super::TableCtx,
    /// The role's selectable columns, or nothing when they cannot be listed.
    selectable: Option<BTreeSet<String>>,
}

impl Access {
    /// Whether the role holds the permission an operation of this kind needs.
    /// Without it the tool can only refuse.
    fn may(&self, operation: McpTableOperationKind) -> bool {
        match operation {
            McpTableOperationKind::Query => self.ctx.can_select,
            McpTableOperationKind::Insert => self.ctx.can_insert,
            McpTableOperationKind::Update => self.ctx.can_update,
            McpTableOperationKind::Delete => self.ctx.can_delete,
        }
    }

    /// The table's place in the view being built: it is in the view from here
    /// on, whether or not a column of it follows.
    fn draft<'d>(&self, drafts: &'d mut BTreeMap<String, Draft>) -> &'d mut Draft {
        drafts.entry(self.base.clone()).or_insert_with(|| Draft {
            table: self.table,
            may_select: self.ctx.can_select,
            selectable: self.selectable.clone(),
            read: BTreeSet::new(),
            write: BTreeSet::new(),
        })
    }
}

fn column_set(columns: &Option<Vec<String>>) -> Option<BTreeSet<String>> {
    columns
        .as_ref()
        .map(|columns| columns.iter().cloned().collect())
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
                        .map(Touch::Root)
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
                        .map(|table| Touch::Operation(table, operation.operation))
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
            for touch in &tool.touches {
                self.touch(role, touch, &mut drafts);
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
        // The numbers the role may ask for, when the deployment publishes the
        // metric tools to it: described after the tables, and searched with
        // them.
        let cubes = cubes::cubes_of(self.metadata, self.catalogs, role);
        let schema_text = cubes::describe(schema_text::describe_schema(&schema), &cubes);
        let mut schema_items = schema_text::index(&schema);
        schema_items.extend(schema_text::index_items(cubes::records(&cubes)));
        RoleView {
            role: role.to_string(),
            tools,
            tables,
            rules: Vec::new(),
            examples: Vec::new(),
            skills: Vec::new(),
            instructions: String::new(),
            schema_whole: schema_text::served_whole(&schema_text),
            schema_items,
            schema_text,
        }
    }

    /// What `role` may do on `table`, or nothing when the table is not the one
    /// its name reaches.
    fn access(&self, role: &str, table: TableRef) -> Option<Access> {
        let entry = self.tables.entry(table);
        let base = donat_schema::table_base_name(entry);
        // Two tables may go by one name; a call that names it reaches the
        // first, so the first is the one described.
        if self.tables.by_base_name(&base) != Some(table) {
            return None;
        }
        // An agent session is never a backend request, so a `backend_only`
        // insert permission grants it nothing.
        let ctx = super::entry_ctx(
            self.metadata,
            self.catalogs,
            self.tables.source(table),
            entry,
            role,
            false,
        );
        let selectable = column_set(&ctx.selectable_cols);
        Some(Access {
            table,
            base,
            ctx,
            selectable,
        })
    }

    /// Add what one touch of a published tool lets `role` use.
    ///
    /// Each touch is held to the permission it needs, not to any permission:
    /// a selection needs select, an insert needs insert, an update needs
    /// update and a delete needs delete. A tool the role holds no such
    /// permission for can only refuse, and what a refusal is about is not the
    /// role's to hear of.
    fn touch(&self, role: &str, touch: &Touch, drafts: &mut BTreeMap<String, Draft>) {
        match touch {
            Touch::Operation(table, operation) => {
                let Some(access) = self.access(role, *table) else {
                    return;
                };
                if !access.may(*operation) {
                    return;
                }
                let draft = access.draft(drafts);
                // `where`, `order_by`, `columns` and `returning` may name any
                // column the role selects.
                if matches!(
                    operation,
                    McpTableOperationKind::Query
                        | McpTableOperationKind::Update
                        | McpTableOperationKind::Delete
                ) {
                    draft
                        .read
                        .extend(access.selectable.iter().flatten().cloned());
                }
                // What a role writes it need not be able to read.
                let written = match operation {
                    McpTableOperationKind::Insert => column_set(&access.ctx.insertable_cols),
                    McpTableOperationKind::Update => column_set(&access.ctx.updatable_cols),
                    McpTableOperationKind::Query | McpTableOperationKind::Delete => None,
                };
                draft.write.extend(written.into_iter().flatten());
            }
            Touch::Root(root) => {
                // A mutation root the role may not run refuses the call
                // before anything under it is read back.
                if let Some(writes) = root.writes {
                    let Some(access) = self.access(role, root.table) else {
                        return;
                    };
                    if !access.may(writes) {
                        return;
                    }
                    access.draft(drafts);
                }
                for (table, named) in &root.selected {
                    let Some(access) = self.access(role, *table) else {
                        continue;
                    };
                    if !access.ctx.can_select {
                        continue;
                    }
                    let draft = access.draft(drafts);
                    match &access.selectable {
                        Some(selectable) => {
                            draft.read.extend(named.intersection(selectable).cloned());
                        }
                        // The role selects every column and they cannot be
                        // listed: what the query names is all that is known.
                        None => draft.read.extend(named.iter().cloned()),
                    }
                }
            }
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
            may_select: draft.may_select,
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
                .all(|tool| view.tools.contains(tool) || self.metric_tool_for(tool, &view.role))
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

    /// Whether `tool` is `query_cube` and `metrics:` publishes it to `role`.
    fn metric_tool_for(&self, tool: &str, role: &str) -> bool {
        tool == donat_metadata::cubes::QUERY_CUBE
            && self
                .metadata
                .mcp
                .metrics
                .as_ref()
                .is_some_and(|metrics| self.admits(&metrics.permissions, role))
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
