//! Query planning: one GraphQL operation -> Vec<RootField> (IR).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use donat_catalog_types::{Catalog, ColumnInfo, FunctionInfo, TableInfo};
use donat_ir::*;
use donat_metadata::{
    Columns, Metadata, QualifiedTable, SelectPermission, Source, SourceKind, TableEntry,
};
use graphql_parser::query::{
    Definition, Document, Field as GqlField, OperationDefinition, Selection, SelectionSet,
    Value as GqlValue,
};
use serde_json::{Map as JsonMap, Value as Json};

use crate::commands::{CompiledCommand, CompiledSourceCommandCatalog};
use crate::naming::{column_db_name, column_graphql_name, root_names, table_base_name};
use crate::process_effects::{FinalizedCompiledCommand, FinalizedSourceCommandCatalog};

/// Per-request session: an explicit role + X-Donat-*/X-Hasura-* variables
/// (keys lower-cased). There is no admin role — every access goes through an
/// explicit per-role permission.
#[derive(Debug, Clone)]
pub struct Session {
    pub role: String,
    pub vars: HashMap<String, String>,
    /// True when x-donat-use-backend-only-permissions enables
    /// backend_only mutation permissions for this request.
    pub backend_request: bool,
}

impl Session {
    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars
            .get(&name.to_ascii_lowercase())
            .map(|s| s.as_str())
    }
}

/// Refuse a document whose fragments reach themselves.
///
/// `{ product { ...a } } fragment a on product { ...b } fragment b on product
/// { ...a }` is accepted by the parser and has two braces of nesting, so the
/// depth guard passes it. Everything that walks a selection set afterwards
/// recurses forever on it. One traversal here, before any of them.
fn refuse_fragment_cycles(fragments: &Fragments) -> Result<(), PlanError> {
    fn reaches(
        name: &str,
        fragments: &Fragments,
        path: &mut Vec<String>,
        done: &mut HashSet<String>,
    ) -> Option<String> {
        if path.iter().any(|seen| seen == name) {
            return Some(name.to_string());
        }
        if done.contains(name) {
            return None;
        }
        let fragment = fragments.get(name)?;
        path.push(name.to_string());
        let found = spreads_of(&fragment.selection_set)
            .into_iter()
            .find_map(|spread| reaches(&spread, fragments, path, done));
        path.pop();
        done.insert(name.to_string());
        found
    }

    let mut done = HashSet::new();
    for name in fragments.keys() {
        let mut path = Vec::new();
        if let Some(cycle) = reaches(name, fragments, &mut path, &mut done) {
            return Err(PlanError::new(
                "$",
                "validation-failed",
                format!("fragment \"{cycle}\" spreads itself, directly or through another"),
            ));
        }
    }
    Ok(())
}

/// Every fragment named by a spread anywhere in one selection set.
fn spreads_of(selection_set: &SelectionSet<'static, String>) -> Vec<String> {
    let mut found = Vec::new();
    for selection in &selection_set.items {
        match selection {
            Selection::FragmentSpread(spread) => found.push(spread.fragment_name.clone()),
            Selection::Field(field) => found.extend(spreads_of(&field.selection_set)),
            Selection::InlineFragment(inline) => found.extend(spreads_of(&inline.selection_set)),
        }
    }
    found
}

/// Fields in one selection set, following fragment spreads once each.
fn count_nodes(
    selection_set: &SelectionSet<'static, String>,
    fragments: &Fragments,
    seen: &mut HashSet<String>,
) -> usize {
    let mut total = 0;
    for selection in &selection_set.items {
        match selection {
            Selection::Field(field) => {
                total += 1;
                total += count_nodes(&field.selection_set, fragments, seen);
            }
            Selection::InlineFragment(inline) => {
                total += count_nodes(&inline.selection_set, fragments, seen);
            }
            Selection::FragmentSpread(spread) => {
                if !seen.insert(spread.fragment_name.clone()) {
                    continue;
                }
                if let Some(fragment) = fragments.get(&spread.fragment_name) {
                    total += count_nodes(&fragment.selection_set, fragments, seen);
                }
                seen.remove(&spread.fragment_name);
            }
        }
    }
    total
}

pub(crate) fn is_session_var_name(name: &str) -> bool {
    name.get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("x-donat-"))
        || name
            .get(..9)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("x-hasura-"))
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct PlanError {
    pub message: String,
    pub code: &'static str,
    pub path: String,
}

impl PlanError {
    pub fn new(path: &str, code: &'static str, message: impl Into<String>) -> Self {
        PlanError {
            message: message.into(),
            code,
            path: path.to_string(),
        }
    }

    pub fn validation(path: &str, message: impl Into<String>) -> Self {
        Self::new(path, "validation-failed", message)
    }

    /// Donat v2 GraphQL error body.
    pub fn to_graphql(&self) -> Json {
        serde_json::json!({
            "errors": [{
                "extensions": { "path": self.path, "code": self.code },
                "message": self.message,
            }]
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootKind {
    Select,
    ByPk,
    Aggregate,
}

/// What a root field reads from: a tracked table or a tracked function
/// returning rows of a tracked table.
#[derive(Debug, Clone, Copy)]
enum RootSource {
    Table(usize),
    Function(usize),
}

/// A planned operation, ready for sqlgen.
#[derive(Debug, Clone)]
pub enum Plan {
    Query(Vec<RootField>),
    /// Mutation root fields, executed sequentially in one transaction.
    Mutation(Vec<MutationRoot>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MutationKind {
    Insert,
    InsertOne,
    Update,
    UpdateByPk,
    Delete,
    DeleteByPk,
}

pub(crate) type Fragments<'a> =
    HashMap<String, &'a graphql_parser::query::FragmentDefinition<'static, String>>;

/// Planning context for a tracked table resolved against the catalog.
/// `perm: None` marks a permission-filter context: the bool_exp being
/// parsed was authored in metadata, so it may reference any column or
/// relationship regardless of the role's select permission.
pub(crate) struct TableCtx<'a> {
    pub(crate) entry: &'a TableEntry,
    pub(crate) info: &'a TableInfo,
    /// The select permissions in effect: empty = permission-filter context
    /// (anything goes); one = a plain role; several = an inherited role
    /// combining its parents.
    pub(crate) perms: Vec<&'a SelectPermission>,
    pub(crate) type_name: String,
}

fn perm_grants_column(p: &SelectPermission, name: &str) -> bool {
    match &p.columns {
        Columns::Star => true,
        Columns::List(cols) => cols.iter().any(|c| c == name),
    }
}

impl<'a> TableCtx<'a> {
    /// The effective select-permission limit: the max across parents
    /// (None as soon as any parent is unlimited).
    pub(crate) fn select_perm_limit(&self) -> Option<u64> {
        if self.perms.is_empty() {
            return None;
        }
        let mut max = 0u64;
        for p in &self.perms {
            let l = p.limit?;
            max = max.max(l);
        }
        Some(max)
    }

    pub(crate) fn allow_aggregations(&self) -> bool {
        self.perms.iter().any(|p| p.allow_aggregations)
    }

    pub(crate) fn computed_field_allowed(&self, name: &str) -> bool {
        self.perms
            .iter()
            .any(|p| p.computed_fields.iter().any(|c| c == name))
    }

    /// Parents granting this column (for cell-level guards).
    pub(crate) fn granting_perms(&self, name: &str) -> Vec<&'a SelectPermission> {
        self.perms
            .iter()
            .copied()
            .filter(|p| perm_grants_column(p, name))
            .collect()
    }

    pub(crate) fn column_allowed(&self, name: &str) -> bool {
        if self.info.column(name).is_none() {
            return false;
        }
        if self.perms.is_empty() {
            return true;
        }
        self.perms.iter().any(|p| perm_grants_column(p, name))
    }

    /// Whether the role may select at least one column. Roles with
    /// `columns: []` still aggregate via count, but Donat omits
    /// column-typed arguments (e.g. `count(columns:)`) from their schema.
    pub(crate) fn any_column_allowed(&self) -> bool {
        self.info
            .columns
            .iter()
            .any(|c| self.column_allowed(&c.name))
    }

    pub(crate) fn column_allowed_for_filter(&self, name: &str, is_permission: bool) -> bool {
        self.column_db_name_for_filter(name, is_permission)
            .is_some_and(|db_name| {
                if is_permission {
                    self.info.column(&db_name).is_some()
                } else {
                    self.column_raw_allowed(&db_name)
                }
            })
    }

    /// How the role reads `name`, when it reads it masked: when every
    /// permission that grants the column masks it. A role that also holds a
    /// permission granting it plainly reads it plainly.
    pub(crate) fn column_mask(&self, name: &str) -> Option<donat_metadata::ColumnMask> {
        let granting: Vec<_> = self
            .perms
            .iter()
            .filter(|p| perm_grants_column(p, name))
            .collect();
        let first = granting.first()?;
        let mask = *first.masks.get(name)?;
        granting
            .iter()
            .all(|p| p.masks.contains_key(name))
            .then_some(mask)
    }

    /// Whether the role may use the raw value of `name`: read it unmasked,
    /// and so filter, sort, group and aggregate by it.
    pub(crate) fn column_raw_allowed(&self, name: &str) -> bool {
        self.column_allowed(name) && self.column_mask(name).is_none()
    }

    pub(crate) fn column_info(&self, name: &str) -> Option<&'a ColumnInfo> {
        self.info.column(name)
    }

    pub(crate) fn column_graphql_name(&self, db_name: &str) -> String {
        column_graphql_name(self.entry, db_name)
    }

    pub(crate) fn column_db_name(&self, graphql_name: &str) -> Option<String> {
        let db_name = column_db_name(self.entry, graphql_name);
        self.info.column(&db_name).map(|_| db_name)
    }

    pub(crate) fn column_db_name_for_filter(
        &self,
        name: &str,
        is_permission: bool,
    ) -> Option<String> {
        if is_permission && self.info.column(name).is_some() {
            Some(name.to_string())
        } else {
            self.column_db_name(name)
        }
    }
}

pub struct PlannerIndex {
    pub(crate) capabilities: donat_backend::Capabilities,
    /// "schema.name" -> index into `tables`.
    by_table: HashMap<String, usize>,
    /// root field name -> (kind, source).
    roots: HashMap<String, (RootKind, RootSource)>,
    /// mutation root field name -> (kind, table index).
    pub(crate) mutation_roots: HashMap<String, (MutationKind, usize)>,
    /// mutation root field name -> function index (exposed_as: mutation).
    mutation_function_roots: HashMap<String, usize>,
    /// Write-permission validators, compiled once per source.
    pub(crate) validators: crate::validators::ValidatorIndex,
}

pub struct Planner<'a> {
    /// When false (DONAT_GRAPHQL_INFER_FUNCTION_PERMISSIONS=false),
    /// tracked functions need an explicit per-role permission entry.
    pub infer_function_permissions: bool,
    /// Relay mode (/v1beta1/relay): `<t>_connection` roots, global ids.
    pub relay: bool,
    inherited_roles: &'a [donat_metadata::InheritedRole],
    metadata: &'a Metadata,
    remote_schemas: &'a [donat_metadata::RemoteSchema],
    pub(crate) catalog: &'a Catalog,
    tables: &'a [TableEntry],
    functions: &'a [donat_metadata::FunctionEntry],
    commands: Option<&'a CompiledSourceCommandCatalog>,
    finalized_commands: Option<&'a FinalizedSourceCommandCatalog>,
    source_kind: SourceKind,
    /// Used only while compiling the role-independent composite schema. It
    /// contributes command type information for GraphQL validation, while the
    /// cached role schemas and request planner still enforce explicit roles.
    pub(crate) expose_all_commands: bool,
    /// Request-time material for file attachments (spec 008): the resolved
    /// storage registry plus the clock the URLs in this response are signed
    /// against. Absent while compiling the role-independent schema, which needs
    /// the *shape* of a file column but never a signature.
    pub(crate) storage: Option<&'a donat_storage::RequestContext<'a>>,
    /// The tenancy declaration, present only on the planner for the source it
    /// names. It is resolved once here rather than looked up per table so that
    /// a planner for an untenanted source cannot accidentally consult it.
    pub(crate) tenancy: Option<&'a donat_metadata::TenancyMetadata>,
    /// In-tenant grants, present only on the planner for the source they name.
    pub(crate) iam: Option<&'a donat_metadata::IamMetadata>,
    /// Plan entitlements, present only on the planner for the source they name.
    pub(crate) quotas: Option<&'a donat_metadata::QuotaMetadata>,
    index: Arc<PlannerIndex>,
}

/// Command catalog and source constraints carried by a planner.
///
/// Commands are source-local: a catalog may be present only for the source it
/// was compiled against, and its roots are supported only by Postgres.
struct CommandPlannerConfig<'a> {
    commands: Option<&'a CompiledSourceCommandCatalog>,
    finalized_commands: Option<&'a FinalizedSourceCommandCatalog>,
    source_kind: SourceKind,
    expose_all_commands: bool,
}

impl std::ops::Deref for Planner<'_> {
    type Target = PlannerIndex;

    fn deref(&self) -> &Self::Target {
        &self.index
    }
}

fn capabilities_for_source(kind: SourceKind) -> donat_backend::Capabilities {
    match kind {
        SourceKind::Sqlite => donat_backend::capabilities::sqlite(),
        SourceKind::Mysql => donat_backend::capabilities::mysql(),
        SourceKind::Clickhouse => donat_backend::capabilities::clickhouse(),
        SourceKind::Postgres => donat_backend::capabilities::postgres(),
    }
}

impl<'a> Planner<'a> {
    pub fn supports_relay(&self) -> bool {
        self.capabilities.relay
    }

    pub fn new(metadata: &'a Metadata, catalog: &'a Catalog) -> Self {
        if let Some(source) = metadata
            .sources
            .iter()
            .find(|source| source.name == "default")
            .or_else(|| metadata.sources.first())
        {
            return Self::for_source(metadata, source, catalog);
        }
        Self::from_parts(
            metadata,
            catalog,
            &[],
            &[],
            CommandPlannerConfig {
                commands: None,
                finalized_commands: None,
                source_kind: SourceKind::Postgres,
                expose_all_commands: false,
            },
            Self::compile_index_parts(
                &[],
                &[],
                donat_backend::capabilities::postgres(),
                crate::validators::ValidatorIndex::default(),
            ),
        )
    }

    /// Construct a planner for one exact metadata source. The composite
    /// planner uses this to preserve all source-local authority.
    pub fn for_source(metadata: &'a Metadata, source: &'a Source, catalog: &'a Catalog) -> Self {
        let index = Self::compile_index(source, catalog);
        Self::for_source_with_index(metadata, source, catalog, index)
    }

    pub(crate) fn compile_index(source: &Source, catalog: &Catalog) -> Arc<PlannerIndex> {
        let capabilities = capabilities_for_source(source.kind);
        Self::compile_index_parts(
            &source.tables,
            &source.functions,
            capabilities,
            crate::validators::ValidatorIndex::build(source, catalog),
        )
    }

    pub(crate) fn for_source_with_index(
        metadata: &'a Metadata,
        source: &'a Source,
        catalog: &'a Catalog,
        index: Arc<PlannerIndex>,
    ) -> Self {
        Self::for_source_with_index_and_commands(
            metadata, source, catalog, index, None, None, false,
        )
    }

    pub(crate) fn for_source_with_index_and_commands(
        metadata: &'a Metadata,
        source: &'a Source,
        catalog: &'a Catalog,
        index: Arc<PlannerIndex>,
        commands: Option<&'a CompiledSourceCommandCatalog>,
        finalized_commands: Option<&'a FinalizedSourceCommandCatalog>,
        expose_all_commands: bool,
    ) -> Self {
        let mut planner = Self::from_parts(
            metadata,
            catalog,
            source.tables.as_slice(),
            source.functions.as_slice(),
            CommandPlannerConfig {
                commands,
                finalized_commands,
                source_kind: source.kind,
                expose_all_commands,
            },
            index,
        );
        // Tenancy names one source. A planner for any other source must not
        // see the declaration at all, so this is the only place it is attached.
        planner.tenancy = metadata
            .tenancy
            .as_ref()
            .filter(|tenancy| tenancy.source == source.name);
        planner.iam = metadata
            .iam
            .as_ref()
            .filter(|iam| iam.source == source.name);
        planner.quotas = metadata
            .quotas
            .as_ref()
            .filter(|quotas| quotas.source == source.name);
        planner
    }

    fn compile_index_parts(
        tables: &[TableEntry],
        functions: &[donat_metadata::FunctionEntry],
        capabilities: donat_backend::Capabilities,
        validators: crate::validators::ValidatorIndex,
    ) -> Arc<PlannerIndex> {
        let mut by_table = HashMap::new();
        let mut roots = HashMap::new();
        for (idx, entry) in tables.iter().enumerate() {
            by_table.insert(
                format!("{}.{}", entry.table.schema(), entry.table.name()),
                idx,
            );
            let names = root_names(entry);
            roots.insert(names.select, (RootKind::Select, RootSource::Table(idx)));
            roots.insert(names.select_by_pk, (RootKind::ByPk, RootSource::Table(idx)));
            roots.insert(
                names.select_aggregate,
                (RootKind::Aggregate, RootSource::Table(idx)),
            );
        }
        let mut mutation_function_roots = HashMap::new();
        for (idx, entry) in functions.iter().enumerate() {
            let base = entry
                .configuration
                .as_ref()
                .and_then(|c| c.custom_name.clone())
                .unwrap_or_else(|| crate::naming::default_base_name(&entry.function));
            let as_mutation = entry
                .configuration
                .as_ref()
                .and_then(|c| c.exposed_as.as_deref())
                == Some("mutation");
            if as_mutation {
                mutation_function_roots.insert(base, idx);
            } else {
                roots.insert(base.clone(), (RootKind::Select, RootSource::Function(idx)));
                roots.insert(
                    format!("{base}_aggregate"),
                    (RootKind::Aggregate, RootSource::Function(idx)),
                );
            }
        }

        let mut mutation_roots = HashMap::new();
        for (idx, entry) in tables.iter().enumerate() {
            let base = table_base_name(entry);
            let custom = entry.configuration.as_ref().map(|c| &c.custom_root_fields);
            let get = |key: &str, default: String| -> String {
                custom.and_then(|m| m.get(key).cloned()).unwrap_or(default)
            };
            mutation_roots.insert(
                get("insert", format!("insert_{base}")),
                (MutationKind::Insert, idx),
            );
            mutation_roots.insert(
                get("insert_one", format!("insert_{base}_one")),
                (MutationKind::InsertOne, idx),
            );
            mutation_roots.insert(
                get("update", format!("update_{base}")),
                (MutationKind::Update, idx),
            );
            mutation_roots.insert(
                get("update_by_pk", format!("update_{base}_by_pk")),
                (MutationKind::UpdateByPk, idx),
            );
            mutation_roots.insert(
                get("delete", format!("delete_{base}")),
                (MutationKind::Delete, idx),
            );
            mutation_roots.insert(
                get("delete_by_pk", format!("delete_{base}_by_pk")),
                (MutationKind::DeleteByPk, idx),
            );
        }

        Arc::new(PlannerIndex {
            capabilities,
            by_table,
            roots,
            mutation_roots,
            mutation_function_roots,
            validators,
        })
    }

    fn from_parts(
        metadata: &'a Metadata,
        catalog: &'a Catalog,
        tables: &'a [TableEntry],
        functions: &'a [donat_metadata::FunctionEntry],
        command_config: CommandPlannerConfig<'a>,
        index: Arc<PlannerIndex>,
    ) -> Self {
        Planner {
            infer_function_permissions: true,
            relay: false,
            inherited_roles: &metadata.inherited_roles,
            metadata,
            remote_schemas: &metadata.remote_schemas,
            catalog,
            tables,
            functions,
            commands: command_config.commands,
            finalized_commands: command_config.finalized_commands,
            source_kind: command_config.source_kind,
            expose_all_commands: command_config.expose_all_commands,
            storage: None,
            tenancy: None,
            iam: None,
            quotas: None,
            index,
        }
    }

    /// Attach the request's storage material. Without it a file column still
    /// exists and still type-checks; only signing a URL for it is refused.
    pub fn with_storage(mut self, storage: &'a donat_storage::RequestContext<'a>) -> Self {
        self.storage = Some(storage);
        self
    }

    /// Whether this planner's source is Postgres. File attachments and
    /// commands are Postgres-only.
    pub(crate) fn is_postgres_source(&self) -> bool {
        self.source_kind == SourceKind::Postgres
    }

    /// The attachment declared on `table.column`, if any.
    ///
    /// This is on the per-column path of every selection, so it must not scan:
    /// callers that already hold the table entry pass it, and a table with no
    /// attachments costs one empty-slice check.
    pub(crate) fn attachment_of<'e>(
        entry: &'e donat_metadata::TableEntry,
        column: &str,
    ) -> Option<&'e donat_metadata::Attachment> {
        if entry.attachments.is_empty() {
            return None;
        }
        entry.attachments.iter().find(|a| a.column == column)
    }

    /// The same, when only the table's name is known — a nested insert, which
    /// happens once per relationship rather than once per column.
    pub(crate) fn attachment_for(
        &self,
        table: &donat_metadata::QualifiedTable,
        column: &str,
    ) -> Option<&'a donat_metadata::Attachment> {
        self.tables
            .iter()
            .find(|entry| {
                !entry.attachments.is_empty()
                    && entry.table.schema() == table.schema()
                    && entry.table.name() == table.name()
            })
            .and_then(|entry| entry.attachments.iter().find(|a| a.column == column))
    }

    /// All query/subscription roots owned by this source, independent of a
    /// request role. Role visibility stays enforced by [`Self::plan`].
    pub fn query_root_names(&self) -> impl Iterator<Item = &str> {
        self.roots.keys().map(String::as_str)
    }

    /// All mutation roots owned by this source. Read-only backends expose no
    /// mutation ownership even though their metadata may contain table CRUD.
    pub fn mutation_root_names(&self) -> impl Iterator<Item = &str> {
        self.standard_mutation_root_names().chain(
            (self.source_kind == SourceKind::Postgres)
                .then_some(())
                .into_iter()
                .flat_map(|_| {
                    self.commands.into_iter().flat_map(|commands| {
                        commands
                            .commands()
                            .map(|command| command.definition().name.as_str())
                    })
                }),
        )
    }

    /// Non-command mutation roots owned by this source. Composite routing
    /// keeps these source-global; command roots are resolved per role because
    /// their visibility is itself part of the generated role schema.
    pub(crate) fn standard_mutation_root_names(&self) -> impl Iterator<Item = &str> {
        let table_roots = self
            .capabilities
            .mutations
            .then_some(())
            .into_iter()
            .flat_map(|_| self.mutation_roots.keys().map(String::as_str));
        let function_roots = self
            .capabilities
            .mutations
            .then_some(())
            .into_iter()
            .flat_map(|_| self.mutation_function_roots.keys().map(String::as_str));
        // The upload root belongs to whichever source declares a file column.
        // Role visibility is still decided when the field is planned; this is
        // only composite routing.
        let file_upload_root = (self.source_kind == SourceKind::Postgres
            && self.capabilities.mutations
            && self.tables().iter().any(|t| !t.attachments.is_empty()))
        .then_some(crate::plan_mutation::FILE_UPLOAD_ROOT);
        table_roots.chain(function_roots).chain(file_upload_root)
    }

    pub(crate) fn command_named(&self, name: &str) -> Option<&CompiledCommand> {
        if self.source_kind != SourceKind::Postgres {
            return None;
        }
        self.commands.and_then(|commands| commands.command(name))
    }

    pub(crate) fn finalized_command_named(&self, name: &str) -> Option<&FinalizedCompiledCommand> {
        if self.source_kind != SourceKind::Postgres {
            return None;
        }
        self.finalized_commands
            .and_then(|commands| commands.command(name))
    }

    pub(crate) fn command_definitions(&self) -> impl Iterator<Item = &CompiledCommand> {
        (self.source_kind == SourceKind::Postgres)
            .then_some(())
            .into_iter()
            .flat_map(|_| {
                self.commands
                    .into_iter()
                    .flat_map(CompiledSourceCommandCatalog::commands)
            })
    }

    pub(crate) fn relay_root_names(&self) -> impl Iterator<Item = String> + '_ {
        std::iter::once("node".to_string()).chain(
            self.tables
                .iter()
                .map(|entry| format!("{}_connection", root_names(entry).select)),
        )
    }

    /// Resolve a tracked table for a role: entry + catalog info + select
    /// permission. `None` means "does not exist for this role".
    pub(crate) fn table_ctx(&self, idx: usize, role: &str) -> Option<TableCtx<'a>> {
        let entry = &self.tables[idx];
        let info = self
            .catalog
            .table(entry.table.schema(), entry.table.name())?;
        let perms = self.role_select_perms(entry, role);
        if perms.is_empty() {
            return None;
        }
        Some(TableCtx {
            entry,
            info,
            perms,
            type_name: table_base_name(entry),
        })
    }

    /// The select permissions a (possibly inherited) role has on a table:
    /// a direct permission overrides the inherited combination.
    fn role_select_perms(&self, entry: &'a TableEntry, role: &str) -> Vec<&'a SelectPermission> {
        self.role_select_perms_from(&entry.select_permissions, role, &mut HashSet::new())
    }

    fn role_select_perms_from<'x>(
        &self,
        list: &'x [donat_metadata::PermissionEntry<SelectPermission>],
        role: &str,
        visiting: &mut HashSet<String>,
    ) -> Vec<&'x SelectPermission> {
        if let Some(permission) = list.iter().find(|permission| permission.role == role) {
            return vec![&permission.permission];
        }
        if !visiting.insert(role.to_owned()) {
            return Vec::new();
        }
        let mut permissions = Vec::new();
        if let Some(inherited) = self
            .inherited_roles
            .iter()
            .find(|inherited| inherited.role_name == role)
        {
            for parent in &inherited.role_set {
                permissions.extend(self.role_select_perms_from(list, parent, visiting));
            }
        }
        visiting.remove(role);
        permissions
    }

    fn permission_declared_for_role<T>(
        &self,
        list: &[donat_metadata::PermissionEntry<T>],
        role: &str,
        visiting: &mut HashSet<String>,
    ) -> bool {
        if list.iter().any(|permission| permission.role == role) {
            return true;
        }
        if !visiting.insert(role.to_owned()) {
            return false;
        }
        let declared = self
            .inherited_roles
            .iter()
            .find(|inherited| inherited.role_name == role)
            .is_some_and(|inherited| {
                inherited
                    .role_set
                    .iter()
                    .any(|parent| self.permission_declared_for_role(list, parent, visiting))
            });
        visiting.remove(role);
        declared
    }

    pub(crate) fn command_table_ctx_by_name(
        &self,
        table: &QualifiedTable,
        role: &str,
    ) -> Option<TableCtx<'a>> {
        let idx = *self
            .by_table
            .get(&format!("{}.{}", table.schema(), table.name()))?;
        let entry = &self.tables[idx];
        let info = self
            .catalog
            .table(entry.table.schema(), entry.table.name())?;
        let command_declared = self.permission_declared_for_role(
            &entry.command_select_permissions,
            role,
            &mut HashSet::new(),
        );
        let perms = if command_declared {
            self.role_select_perms_from(
                &entry.command_select_permissions,
                role,
                &mut HashSet::new(),
            )
        } else {
            self.role_select_perms(entry, role)
        };
        if perms.is_empty() {
            return None;
        }
        Some(TableCtx {
            entry,
            info,
            perms,
            type_name: table_base_name(entry),
        })
    }

    pub(crate) fn resolve_command_role_perm<'x, T: serde::Serialize>(
        &self,
        command_list: &'x [donat_metadata::PermissionEntry<T>],
        ordinary_list: &'x [donat_metadata::PermissionEntry<T>],
        role: &str,
        applies: impl Fn(&T) -> bool,
    ) -> Option<&'x T> {
        if self.permission_declared_for_role(command_list, role, &mut HashSet::new()) {
            self.resolve_role_perm(command_list, role, applies)
        } else {
            self.resolve_role_perm(ordinary_list, role, applies)
        }
    }

    /// The role whose metadata entry owns an already-resolved permission.
    ///
    /// Resolution walks role inheritance, so the permission a request used may
    /// have been declared by an ancestor. Anything keyed on the declaring role
    /// — the validator index, today — must ask for it rather than assume the
    /// request role. Identity is by address: the reference came out of this
    /// very list.
    pub(crate) fn declaring_role<'x, T>(
        list: &'x [donat_metadata::PermissionEntry<T>],
        permission: &T,
    ) -> Option<&'x str> {
        list.iter()
            .find(|entry| std::ptr::eq(&entry.permission, permission))
            .map(|entry| entry.role.as_str())
    }

    /// Resolve a non-select (mutation/function) permission for a role:
    /// a direct permission wins; otherwise the *immediate* parents'
    /// resolved permissions are inherited only when they don't conflict
    /// (i.e. all identical). Resolution is per level: a parent whose own
    /// parents conflict simply contributes nothing.
    pub(crate) fn resolve_role_perm<'x, T: serde::Serialize>(
        &self,
        list: &'x [donat_metadata::PermissionEntry<T>],
        role: &str,
        applies: impl Fn(&T) -> bool,
    ) -> Option<&'x T> {
        let mut visiting = std::collections::HashSet::new();
        self.resolve_role_perm_rec(list, role, &applies, &mut visiting)
    }

    fn resolve_role_perm_rec<'x, T: serde::Serialize>(
        &self,
        list: &'x [donat_metadata::PermissionEntry<T>],
        role: &str,
        applies: &impl Fn(&T) -> bool,
        visiting: &mut std::collections::HashSet<String>,
    ) -> Option<&'x T> {
        if let Some(p) = list
            .iter()
            .find(|p| p.role == role && applies(&p.permission))
        {
            return Some(&p.permission);
        }
        if !visiting.insert(role.to_string()) {
            return None;
        }
        let inherited = self.inherited_roles.iter().find(|r| r.role_name == role)?;
        let mut found: Vec<&T> = vec![];
        for parent in &inherited.role_set {
            if let Some(p) = self.resolve_role_perm_rec(list, parent, applies, visiting) {
                found.push(p);
            }
        }
        visiting.remove(role);
        match found.len() {
            0 => None,
            1 => Some(found[0]),
            _ => {
                let first = serde_json::to_value(found[0]).ok();
                if found.iter().all(|p| serde_json::to_value(p).ok() == first) {
                    Some(found[0])
                } else {
                    None
                }
            }
        }
    }

    /// Is the function permitted for the role (directly or via any
    /// inherited ancestor)? Always true when permissions are inferred.
    fn function_allowed(&self, fentry: &donat_metadata::FunctionEntry, role: &str) -> bool {
        if self.infer_function_permissions {
            return true;
        }
        if fentry.permissions.iter().any(|p| p.role == role) {
            return true;
        }
        self.expand_role(role)
            .iter()
            .any(|parent| fentry.permissions.iter().any(|p| &p.role == parent))
    }

    /// Plan a tracked-function mutation root, if `name` is one.
    pub(crate) fn try_plan_function_mutation(
        &self,
        field: &GqlField<'static, String>,
        fragments: &Fragments,
        vars: &JsonMap<String, Json>,
        session: &Session,
        path: &str,
    ) -> Option<Result<SelectQuery, PlanError>> {
        let &fidx = self.mutation_function_roots.get(&field.name)?;
        let fentry = &self.functions[fidx];
        if !self.function_allowed(fentry, &session.role) {
            return None;
        }
        let finfo = self
            .catalog
            .function(fentry.function.schema(), fentry.function.name())?;
        let Some((rschema, rname)) = &finfo.returns_table else {
            return None;
        };
        let remote = QualifiedTable::Qualified {
            schema: rschema.clone(),
            name: rname.clone(),
        };
        let ctx = self.table_ctx_by_name(&remote, &session.role)?;
        Some((|| {
            let from = self.function_from(fentry, finfo, field, vars, session, path)?;
            self.build_select(
                &ctx,
                RootKind::Select,
                from,
                field,
                fragments,
                vars,
                session,
                path,
            )
        })())
    }

    /// Any function mutation available to the role?
    pub(crate) fn role_has_function_mutation(&self, role: &str) -> bool {
        self.mutation_function_roots
            .values()
            .any(|&idx| self.function_allowed(&self.functions[idx], role))
    }

    /// Conflicting (non-inheritable) mutation permissions of inherited
    /// roles: (role, table name, permission kind).
    /// Deploy-time problems with the write permissions' `validate` lists.
    ///
    /// The serving path refuses publication on these at boot. `donat validate`
    /// is the gate that is supposed to say so *before* a deploy, so it has to
    /// ask the same question rather than assume the index is clean.
    pub fn validator_problems(&self, commands: &[donat_metadata::Command]) -> Vec<String> {
        let mut problems = self.validators.errors().to_vec();
        for source in &self.metadata.sources {
            problems.extend(crate::validators::command_fallback_errors(source, commands));
        }
        problems
    }

    pub fn mutation_permission_conflicts(&self) -> Vec<(String, String, &'static str)> {
        let mut out = vec![];
        for role in self.inherited_roles {
            for entry in self.tables {
                if self.conflicts_in(&entry.insert_permissions, &role.role_name) {
                    out.push((
                        role.role_name.clone(),
                        entry.table.name().to_string(),
                        "insert",
                    ));
                }
                if self.conflicts_in(&entry.update_permissions, &role.role_name) {
                    out.push((
                        role.role_name.clone(),
                        entry.table.name().to_string(),
                        "update",
                    ));
                }
                if self.conflicts_in(&entry.delete_permissions, &role.role_name) {
                    out.push((
                        role.role_name.clone(),
                        entry.table.name().to_string(),
                        "delete",
                    ));
                }
            }
        }
        out
    }

    fn conflicts_in<T: serde::Serialize>(
        &self,
        list: &[donat_metadata::PermissionEntry<T>],
        role: &str,
    ) -> bool {
        if list.iter().any(|p| p.role == role) {
            return false; // a direct permission overrides the parents
        }
        let Some(inherited) = self.inherited_roles.iter().find(|r| r.role_name == role) else {
            return false;
        };
        let mut found = vec![];
        for parent in &inherited.role_set {
            let mut visiting = std::collections::HashSet::new();
            if let Some(p) = self.resolve_role_perm_rec(list, parent, &|_| true, &mut visiting) {
                found.push(p);
            }
        }
        found.len() > 1 && {
            let first = serde_json::to_value(found[0]).ok();
            !found.iter().all(|p| serde_json::to_value(p).ok() == first)
        }
    }

    /// Does the role have any direct or parent permission in the list,
    /// even a conflicting one? (Conflicts hide the field but keep the
    /// mutation root non-empty.)
    pub(crate) fn any_role_perm<T>(
        &self,
        list: &[donat_metadata::PermissionEntry<T>],
        role: &str,
    ) -> bool {
        if list.iter().any(|p| p.role == role) {
            return true;
        }
        self.expand_role(role)
            .iter()
            .any(|parent| list.iter().any(|p| &p.role == parent))
    }

    /// Expand an inherited role into concrete parent roles (recursively,
    /// cycle-safe). A non-inherited role expands to nothing.
    pub(crate) fn expand_role(&self, role: &str) -> Vec<String> {
        let mut out = vec![];
        let mut stack = vec![role.to_string()];
        let mut seen = std::collections::HashSet::new();
        while let Some(current) = stack.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            match self.inherited_roles.iter().find(|r| r.role_name == current) {
                Some(inherited) => {
                    for parent in &inherited.role_set {
                        stack.push(parent.clone());
                    }
                }
                None => {
                    if current != role {
                        out.push(current);
                    }
                }
            }
        }
        out
    }

    /// A permission-filter context: no select permission required.
    fn filter_ctx(&self, idx: usize) -> Option<TableCtx<'a>> {
        let entry = &self.tables[idx];
        let info = self
            .catalog
            .table(entry.table.schema(), entry.table.name())?;
        Some(TableCtx {
            entry,
            info,
            perms: vec![],
            type_name: table_base_name(entry),
        })
    }

    pub(crate) fn table_ctx_by_name(
        &self,
        table: &QualifiedTable,
        role: &str,
    ) -> Option<TableCtx<'a>> {
        let idx = *self
            .by_table
            .get(&format!("{}.{}", table.schema(), table.name()))?;
        self.table_ctx(idx, role)
    }

    /// Context for traversing a relationship inside a bool_exp.
    pub(crate) fn relationship_ctx(
        &self,
        table: &QualifiedTable,
        session: &Session,
        is_permission: bool,
    ) -> Option<TableCtx<'a>> {
        let idx = *self
            .by_table
            .get(&format!("{}.{}", table.schema(), table.name()))?;
        if is_permission {
            self.filter_ctx(idx)
        } else {
            self.table_ctx(idx, &session.role)
        }
    }

    pub(crate) fn tables(&self) -> &'a [TableEntry] {
        self.tables
    }

    pub(crate) fn metadata(&self) -> &'a Metadata {
        self.metadata
    }

    pub(crate) fn catalog_table(&self, table: &QualifiedTable) -> Option<&'a TableInfo> {
        self.catalog.table(table.schema(), table.name())
    }

    pub(crate) fn entry_for(&self, table: &QualifiedTable) -> Option<&'a TableEntry> {
        let idx = *self
            .by_table
            .get(&format!("{}.{}", table.schema(), table.name()))?;
        Some(&self.tables[idx])
    }

    /// Argument list for a computed-field function call: the enclosing
    /// row, the session json, and any extra user-provided `args`.
    pub(crate) fn computed_field_args(
        &self,
        finfo: &FunctionInfo,
        def: &donat_metadata::ComputedFieldDefinition,
        session: &Session,
        user_args: Option<&JsonMap<String, Json>>,
        path: &str,
    ) -> Result<Vec<RowFunctionArg>, PlanError> {
        finfo
            .args
            .iter()
            .map(|a| {
                let is_session = a
                    .name
                    .as_deref()
                    .zip(def.session_argument.as_deref())
                    .is_some_and(|(n, s)| n == s);
                if is_session {
                    return Ok(RowFunctionArg::SessionJson(session_json(session)));
                }
                if a.composite_of.is_some() {
                    return Ok(RowFunctionArg::Row);
                }
                let name = a.name.as_deref().unwrap_or_default();
                match user_args.and_then(|m| m.get(name)) {
                    Some(v) => Ok(RowFunctionArg::Value {
                        value: Scalar::Json(v.clone()),
                        pg_type: a.pg_type.clone(),
                    }),
                    None => Err(PlanError::validation(
                        path,
                        format!("missing function argument: \"{name}\""),
                    )),
                }
            })
            .collect()
    }

    /// Context for planning a mutation: no select permission required
    /// (the mutation-specific permission is checked by the caller).
    /// Whether `name` is a mutation root of this source and, if so, whether
    /// `session`'s role may call it: a table root by the role's insert, update
    /// or delete permission on the table, a tracked function by its
    /// permission, a command by the command's. `None` when this source has no
    /// such root.
    ///
    /// It answers what the planner checks before it plans a root's arguments,
    /// and nothing about them.
    pub fn mutation_root_permitted(&self, name: &str, session: &Session) -> Option<bool> {
        if let Some(&fidx) = self.mutation_function_roots.get(name) {
            return Some(self.function_allowed(&self.functions[fidx], &session.role));
        }
        if let Some(command) = self.command_named(name) {
            return Some(self.command_is_permitted(command.definition(), session));
        }
        let &(kind, idx) = self.mutation_roots.get(name)?;
        let entry = &self.tables[idx];
        let role = session.role.as_str();
        Some(match kind {
            MutationKind::Insert | MutationKind::InsertOne => self
                .resolve_role_perm(&entry.insert_permissions, role, |_| true)
                .is_some(),
            MutationKind::Update | MutationKind::UpdateByPk => self
                .resolve_role_perm(&entry.update_permissions, role, |_| true)
                .is_some(),
            MutationKind::Delete | MutationKind::DeleteByPk => self
                .resolve_role_perm(&entry.delete_permissions, role, |_| true)
                .is_some(),
        })
    }

    pub(crate) fn mutation_table_ctx(&self, idx: usize) -> Option<TableCtx<'a>> {
        self.filter_ctx(idx)
    }

    /// A permission-filter twin of an existing context.
    pub(crate) fn filter_ctx_of(&self, ctx: &TableCtx<'a>) -> TableCtx<'a> {
        TableCtx {
            entry: ctx.entry,
            info: ctx.info,
            perms: vec![],
            type_name: ctx.type_name.clone(),
        }
    }

    pub(crate) fn catalog_function(&self, schema: &str, name: &str) -> Option<&'a FunctionInfo> {
        self.catalog.function(schema, name)
    }

    /// Resolve a relationship (object or array) by field name to
    /// (remote table, join pairs).
    pub(crate) fn relationship_target(
        &self,
        ctx: &TableCtx,
        name: &str,
        path: &str,
    ) -> Option<(QualifiedTable, Vec<(String, String)>)> {
        if !self.capabilities.relationships {
            return None;
        }
        if let Some(rel) = ctx
            .entry
            .object_relationships
            .iter()
            .find(|r| r.name == name)
        {
            return self.object_rel_target(ctx, rel, path).ok();
        }
        if let Some(rel) = ctx
            .entry
            .array_relationships
            .iter()
            .find(|r| r.name == name)
        {
            return self.array_rel_target(ctx, rel, path).ok();
        }
        None
    }

    pub fn plan(
        &self,
        doc: &Document<'static, String>,
        operation_name: Option<&str>,
        variables: &JsonMap<String, Json>,
        session: &Session,
    ) -> Result<Plan, PlanError> {
        let mut fragments: Fragments = HashMap::new();
        let mut operations = vec![];
        for def in &doc.definitions {
            match def {
                Definition::Fragment(f) => {
                    fragments.insert(f.name.clone(), f);
                }
                Definition::Operation(op) => operations.push(op),
            }
        }

        let op = self.pick_operation(&operations, operation_name)?;

        let (selection_set, var_definitions) = match op {
            OperationDefinition::Query(q) => (&q.selection_set, q.variable_definitions.as_slice()),
            OperationDefinition::SelectionSet(s) => (s, [].as_slice()),
            OperationDefinition::Mutation(m) => {
                (&m.selection_set, m.variable_definitions.as_slice())
            }
            // Subscriptions plan exactly like queries; the transport layer
            // decides delivery (currently: one snapshot per `start`).
            OperationDefinition::Subscription(s) => {
                (&s.selection_set, s.variable_definitions.as_slice())
            }
        };

        let vars = effective_variables(variables, var_definitions)?;

        // Before anything walks them. A spread that reaches itself makes
        // every later traversal — this planner's included — recurse until the
        // stack ends, and `query_too_deep` cannot see it because a cycle needs
        // no nesting to express. The GraphQL specification calls it a
        // validation error; so does this.
        refuse_fragment_cycles(&fragments)?;
        self.refuse_if_too_many_nodes(selection_set, &fragments, session)?;
        self.plan_selected(op, selection_set, &fragments, &vars, session)
    }

    /// Refuse an operation that asks for more fields than the role may.
    ///
    /// Counted over the parsed document, before anything is planned, so the
    /// refusal costs one traversal and never a statement. Depth is bounded
    /// elsewhere and is the wrong measure: a hundred roots with a hundred
    /// fields each is ten thousand nodes at depth two.
    ///
    /// A fragment is counted where it is spread, and a cycle among fragments
    /// is counted once — the parser accepts one, and a limit that recursed on
    /// it would hang rather than refuse.
    fn refuse_if_too_many_nodes(
        &self,
        selection_set: &SelectionSet<'static, String>,
        fragments: &Fragments,
        session: &Session,
    ) -> Result<(), PlanError> {
        let Some(ceiling) = self.metadata.limits.nodes.for_role(&session.role) else {
            return Ok(());
        };
        let mut seen = HashSet::new();
        let counted = count_nodes(selection_set, fragments, &mut seen);
        if counted > ceiling as usize {
            return Err(PlanError::new(
                "$",
                "validation-failed",
                format!(
                    "this operation selects {counted} fields and the ceiling for role \"{}\" is \
                     {ceiling}. Ask for fewer fields, or page the lists it walks.",
                    session.role
                ),
            ));
        }
        Ok(())
    }

    /// Plan an operation that the caller has already selected, using a
    /// caller-provided source-local selection and effective variables.
    /// Unlike [`Self::plan`], this does not select an operation or apply
    /// variable defaults.
    pub(crate) fn plan_selected(
        &self,
        operation: &OperationDefinition<'static, String>,
        selection_set: &SelectionSet<'static, String>,
        fragments: &Fragments,
        variables: &JsonMap<String, Json>,
        session: &Session,
    ) -> Result<Plan, PlanError> {
        if matches!(operation, OperationDefinition::Mutation(_)) {
            return self
                .plan_mutation(selection_set, fragments, variables, session)
                .map(Plan::Mutation);
        }

        let mut out = vec![];
        for field in flatten(selection_set, fragments, variables, None)? {
            let alias = field.alias.clone().unwrap_or_else(|| field.name.clone());
            if field.name == "__typename" {
                out.push(RootField::Typename {
                    alias,
                    value: "query_root".to_string(),
                });
                continue;
            }
            let path = format!("$.selectionSet.{}", field.name);
            let not_found = || {
                PlanError::validation(
                    &path,
                    format!("field '{}' not found in type: 'query_root'", field.name),
                )
            };
            if self.relay
                && let Some(root) =
                    self.plan_relay_root(field, fragments, variables, session, &path)?
            {
                out.push(root);
                continue;
            }
            let Some(&(kind, source)) = self.roots.get(&field.name) else {
                return Err(not_found());
            };
            let (ctx, from) = match source {
                RootSource::Table(idx) => {
                    let Some(ctx) = self.table_ctx(idx, &session.role) else {
                        return Err(not_found());
                    };
                    // Donat omits <table>_by_pk from the role's schema unless
                    // the role may select every primary-key column.
                    if kind == RootKind::ByPk
                        && (ctx.info.primary_key.is_empty()
                            || !ctx
                                .info
                                .primary_key
                                .iter()
                                .all(|c| ctx.column_raw_allowed(c)))
                    {
                        return Err(not_found());
                    }
                    let from = FromSource::Table(Table {
                        schema: ctx.info.schema.clone(),
                        name: ctx.info.name.clone(),
                    });
                    (ctx, from)
                }
                RootSource::Function(fidx) => {
                    let fentry = &self.functions[fidx];
                    if !self.infer_function_permissions {
                        let direct = fentry.permissions.iter().any(|p| p.role == session.role);
                        let inherited = self
                            .expand_role(&session.role)
                            .iter()
                            .any(|parent| fentry.permissions.iter().any(|p| &p.role == parent));
                        if !direct && !inherited {
                            return Err(not_found());
                        }
                    }
                    let Some(finfo) = self
                        .catalog
                        .function(fentry.function.schema(), fentry.function.name())
                    else {
                        return Err(not_found());
                    };
                    let Some((rschema, rname)) = &finfo.returns_table else {
                        return Err(not_found());
                    };
                    let remote = QualifiedTable::Qualified {
                        schema: rschema.clone(),
                        name: rname.clone(),
                    };
                    let Some(ctx) = self.table_ctx_by_name(&remote, &session.role) else {
                        return Err(not_found());
                    };
                    let from =
                        self.function_from(fentry, finfo, field, variables, session, &path)?;
                    (ctx, from)
                }
            };
            if kind == RootKind::Aggregate && !ctx.allow_aggregations() {
                return Err(not_found());
            }
            let query = self.build_select(
                &ctx, kind, from, field, fragments, variables, session, &path,
            )?;
            out.push(RootField::Select { alias, query });
        }
        if out.is_empty() {
            return Err(PlanError::validation("$", "selection set cannot be empty"));
        }
        Ok(Plan::Query(out))
    }

    fn pick_operation<'o>(
        &self,
        operations: &[&'o OperationDefinition<'static, String>],
        name: Option<&str>,
    ) -> Result<&'o OperationDefinition<'static, String>, PlanError> {
        match name {
            Some(wanted) => operations
                .iter()
                .find(|op| op_name(op) == Some(wanted))
                .copied()
                .ok_or_else(|| {
                    PlanError::validation(
                        "$",
                        format!("no such operation found in the document: \"{wanted}\""),
                    )
                }),
            None => {
                if operations.len() == 1 {
                    Ok(operations[0])
                } else {
                    Err(PlanError::validation(
                        "$",
                        "exactly one operation has to be present in the document when operationName is not specified",
                    ))
                }
            }
        }
    }

    /// Resolve a tracked function root: map GraphQL `args` onto the
    /// function's declared arguments (substituting the session argument).
    fn function_from(
        &self,
        fentry: &donat_metadata::FunctionEntry,
        finfo: &FunctionInfo,
        field: &GqlField<'static, String>,
        vars: &JsonMap<String, Json>,
        session: &Session,
        path: &str,
    ) -> Result<FromSource, PlanError> {
        let session_argument = fentry
            .configuration
            .as_ref()
            .and_then(|c| c.session_argument.as_deref());

        let user_args = field
            .arguments
            .iter()
            .find(|(name, _)| name == "args")
            .map(|(_, v)| value_to_json(v, vars, path))
            .transpose()?
            .unwrap_or(Json::Object(JsonMap::new()));
        let user_args = user_args
            .as_object()
            .cloned()
            .ok_or_else(|| PlanError::validation(path, "expected an object for 'args'"))?;

        let mut args = vec![];
        for (i, arg) in finfo.args.iter().enumerate() {
            if let (Some(name), Some(sess_arg)) = (&arg.name, session_argument)
                && name == sess_arg
            {
                args.push(FunctionArgValue {
                    name: arg.name.clone(),
                    value: Scalar::Json(Json::String(session_json(session))),
                    pg_type: arg.pg_type.clone(),
                });
                continue;
            }
            let value = arg.name.as_ref().and_then(|n| user_args.get(n)).cloned();
            match value {
                Some(value) => args.push(FunctionArgValue {
                    name: arg.name.clone(),
                    value: Scalar::Json(value),
                    pg_type: arg.pg_type.clone(),
                }),
                // Arguments with a DEFAULT may be omitted (named notation
                // keeps the remaining arguments unambiguous).
                None if arg.has_default => {}
                None => {
                    return Err(PlanError::validation(
                        path,
                        format!(
                            "missing function argument: \"{}\"",
                            arg.name.clone().unwrap_or_else(|| format!("${i}"))
                        ),
                    ));
                }
            }
        }

        Ok(FromSource::Function {
            schema: finfo.schema.clone(),
            name: finfo.name.clone(),
            args,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn build_select(
        &self,
        ctx: &TableCtx,
        kind: RootKind,
        from: FromSource,
        field: &GqlField<'static, String>,
        fragments: &Fragments,
        vars: &JsonMap<String, Json>,
        session: &Session,
        path: &str,
    ) -> Result<SelectQuery, PlanError> {
        let mut user_where = None;
        let mut order_by = vec![];
        let mut limit = None;
        let mut offset = None;
        let mut distinct_on: Vec<String> = vec![];
        let mut pk_predicate = vec![];

        for (arg_name, arg_value) in &field.arguments {
            let value = value_to_json(arg_value, vars, path)?;
            match (kind, arg_name.as_str()) {
                (RootKind::ByPk, col) => {
                    let Some(db_col) = ctx.column_db_name(col) else {
                        return Err(unexpected_arg(path, col));
                    };
                    if !ctx.info.primary_key.iter().any(|c| c == &db_col)
                        || !ctx.column_raw_allowed(&db_col)
                    {
                        return Err(unexpected_arg(path, col));
                    }
                    let pg_type = ctx.info.column(&db_col).unwrap().sql_type().to_string();
                    pk_predicate.push(BoolExp::Compare {
                        column: db_col,
                        pg_type,
                        op: CompareOp::Eq(Scalar::Json(value)),
                    });
                }
                // An optional argument given as null is one that was not
                // given: no filter, no order, no limit.
                (_, "where" | "order_by" | "limit" | "offset" | "distinct_on")
                    if value.is_null() => {}
                (_, "where") => {
                    let where_path = format!("{path}.args.where");
                    user_where =
                        Some(self.parse_bool_exp(&value, ctx, session, false, &where_path)?);
                }
                (_, "order_by") => {
                    order_by = self.parse_order_by(&value, ctx, session, path)?;
                }
                (_, "limit") => limit = Some(parse_non_negative(&value, path, "limit")?),
                (_, "offset") => offset = Some(parse_non_negative(&value, path, "offset")?),
                (_, "distinct_on") if self.capabilities.distinct_on => {
                    distinct_on = parse_columns_arg(&value, ctx, path)?;
                }
                // Tracked-function / computed-field arguments are consumed
                // by the caller.
                (_, "args")
                    if matches!(
                        from,
                        FromSource::Function { .. } | FromSource::RowFunction { .. }
                    ) => {}
                (_, other) => return Err(unexpected_arg(path, other)),
            }
        }

        if kind == RootKind::ByPk {
            for pk in &ctx.info.primary_key {
                if !pk_predicate
                    .iter()
                    .any(|p| matches!(p, BoolExp::Compare { column, .. } if column == pk))
                {
                    return Err(PlanError::validation(
                        path,
                        format!(
                            "missing required field argument: \"{}\"",
                            ctx.column_graphql_name(pk)
                        ),
                    ));
                }
            }
        }

        // DISTINCT ON columns must lead ORDER BY.
        if !distinct_on.is_empty() {
            let mut prefix: Vec<OrderBy> = distinct_on
                .iter()
                .filter(|c| {
                    !order_by
                        .iter()
                        .any(|ob| matches!(&ob.target, OrderByTarget::Column(col) if col == *c))
                })
                .map(|c| OrderBy {
                    target: OrderByTarget::Column(c.clone()),
                    direction: OrderDirection::Asc,
                    nulls: NullsOrder::Last,
                })
                .collect();
            prefix.append(&mut order_by);
            order_by = prefix;
        }

        // Merge user where with the role's row filter.
        let perm_filter = self.permission_predicate(ctx, session, path)?;
        let mut predicates = pk_predicate;
        if let Some(w) = user_where {
            predicates.push(w);
        }
        if let Some(p) = perm_filter {
            predicates.push(p);
        }
        let predicate = match predicates.len() {
            0 => None,
            1 => predicates.pop(),
            _ => Some(BoolExp::And(predicates)),
        };

        // The permission limit caps what clients see: on plain selects it
        // merges into LIMIT; on aggregates it only caps `nodes` (the
        // aggregate itself is computed over the full filtered set).
        let mut nodes_limit = None;
        if kind != RootKind::ByPk
            && let Some(perm_limit) = ctx.select_perm_limit()
        {
            if kind == RootKind::Aggregate {
                nodes_limit = Some(perm_limit);
            } else {
                limit = Some(limit.map_or(perm_limit, |l: u64| l.min(perm_limit)));
            }
        }

        let fields = match kind {
            RootKind::Aggregate => self.walk_aggregate_selection(
                ctx,
                &field.selection_set,
                fragments,
                vars,
                session,
                path,
            )?,
            _ => self.walk_table_selection(
                ctx,
                &field.selection_set,
                fragments,
                vars,
                session,
                path,
            )?,
        };

        Ok(SelectQuery {
            from,
            fields,
            predicate,
            order_by,
            limit,
            nodes_limit,
            offset,
            distinct_on,
            single: kind == RootKind::ByPk,
        })
    }

    /// The role's row filter as an IR predicate (session vars substituted),
    /// with this deployment's tenant predicate ANDed onto it.
    /// Parsed in a permission-filter context: the filter may reference
    /// columns outside the role's column mask.
    ///
    /// The tenant is ANDed *here* rather than inside [`Self::combined_filter`]
    /// for one reason worth stating: `combined_filter` answers `None` — no
    /// restriction — as soon as any of the role's filters is `{}`. A role with
    /// an unrestricted filter on a tenanted table is the ordinary case, and it
    /// is exactly the case that must still be scoped. Applying the tenant
    /// after the OR of the role's filters, rather than inside it, is what
    /// makes `filter: {}` mean "every row of my tenant" instead of "every row".
    ///
    /// An empty `ctx.perms` is not a role's view of a table: it is the context
    /// used while parsing a permission's own filter, where the tenant is
    /// already being applied one level up. Adding it again there would compare
    /// the same column twice and, in a relationship filter, against the wrong
    /// row.
    pub(crate) fn permission_predicate(
        &self,
        ctx: &TableCtx,
        session: &Session,
        path: &str,
    ) -> Result<Option<BoolExp>, PlanError> {
        self.permission_predicate_scoped(ctx, session, true, path)
    }

    /// [`Self::permission_predicate`], with the tenant bound optionally left
    /// off.
    ///
    /// One caller passes `false`: a command step that declared
    /// `tenant: unscoped`, which is how somebody reads the invitation that
    /// admits them to a tenant they do not belong to yet. It is legal only
    /// under `unscoped_steps: audited`, only on a `select_one` keyed on a
    /// unique constraint, and only when the command then declares
    /// `tenant: { from: <this step> }` — so the rest of the statement is
    /// scoped by what that row said. `donat validate` lists every one.
    pub(crate) fn permission_predicate_scoped(
        &self,
        ctx: &TableCtx,
        session: &Session,
        apply_tenant: bool,
        path: &str,
    ) -> Result<Option<BoolExp>, PlanError> {
        let tenant = apply_tenant.then_some(crate::tenancy::TenantRef::Session);
        self.permission_predicate_full(ctx, session, tenant.as_ref(), true, path)
    }

    /// [`Self::permission_predicate_scoped`], with the tenant taken from
    /// wherever the caller says it lives and the grant bound optionally left
    /// off.
    ///
    /// `tenant: None` leaves the tenant bound off entirely — the one unscoped
    /// step. The command plane passes the step arm for every read placed after
    /// the step its command takes its tenant from, so those reads are bounded
    /// by what that step resolved rather than by a session that carries no
    /// tenant (`knowledgebase/declarative-saas/decisions/101-*`).
    ///
    /// Command steps pass `apply_iam: false`. A command is authorized once, by
    /// its own action, and its steps run under a separate narrower permission
    /// plane that never falls back to the ordinary one. Applying the *table's*
    /// action inside it as well would mean a merchant had to grant
    /// `orders:read` before `cancel_order` would run — two grants for one
    /// operation, one of which nobody asked for.
    pub(crate) fn permission_predicate_full(
        &self,
        ctx: &TableCtx,
        session: &Session,
        tenant: Option<&crate::tenancy::TenantRef>,
        apply_iam: bool,
        path: &str,
    ) -> Result<Option<BoolExp>, PlanError> {
        let declared = self.combined_filter(ctx, &ctx.perms, session, path)?;
        if ctx.perms.is_empty() {
            return Ok(declared);
        }
        let tenant = match tenant {
            Some(tenant) => self.tenant_predicate(ctx, session, tenant, path)?,
            None => None,
        };
        let bounded = match (declared, tenant) {
            (Some(declared), Some(tenant)) => Some(BoolExp::And(vec![declared, tenant])),
            (Some(declared), None) => Some(declared),
            (None, Some(tenant)) => Some(tenant),
            (None, None) => None,
        };
        if !apply_iam {
            return Ok(bounded);
        }
        // A governed role sees the rows its grants allow. A read is the one
        // operation where "no action" answering with no rows is the right
        // shape: it is what a role that cannot see a table already gets.
        self.with_iam(
            bounded,
            ctx,
            session,
            donat_metadata::IamOperation::Select,
            path,
        )
    }

    /// A declared file column's projection (spec 008): the closed object built
    /// from the upload row the column points at.
    ///
    /// The URL inside it is signed by the database, per row, from material this
    /// request resolved — so the response is still assembled entirely in
    /// Postgres and the engine never walks it.
    /// The inherited-role cell guard for one column.
    ///
    /// When a role inherits several parents and only some of them grant the
    /// column, the value is NULL on rows the granting parents cannot see. Both
    /// the plain-column and the file-column branch call this, so the rule
    /// cannot be applied in one place and forgotten in the other — which is
    /// exactly how a signed URL once escaped it.
    pub(crate) fn inherited_column_guard(
        &self,
        ctx: &TableCtx<'a>,
        db_name: &str,
        session: &Session,
        path: &str,
    ) -> Result<Option<BoolExp>, PlanError> {
        let granting = ctx.granting_perms(db_name);
        if ctx.perms.len() > 1 && granting.len() < ctx.perms.len() {
            self.combined_filter(ctx, &granting, session, path)
        } else {
            Ok(None)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn file_ref_value(
        &self,
        ctx: &TableCtx<'a>,
        db_name: &str,
        field: &GqlField<'static, String>,
        fragments: &Fragments,
        vars: &JsonMap<String, Json>,
        path: &str,
        guard: Option<BoolExp>,
    ) -> Result<FieldValue, PlanError> {
        let type_name = format!("{}_{db_name}_file", ctx.type_name);
        if field.selection_set.items.is_empty() {
            return Err(PlanError::validation(
                path,
                format!(
                    "field '{}' of type '{type_name}' must have a selection of subfields",
                    field.name
                ),
            ));
        }

        let Some(storage) = self.storage else {
            return Err(PlanError::validation(
                path,
                format!(
                    "field '{}' is not available: this deployment has no storage configuration",
                    field.name
                ),
            ));
        };
        let attachment_key = format!(
            "{}.{}.{db_name}",
            ctx.entry.table.schema(),
            ctx.entry.table.name()
        );
        let Some(spec) = storage.registry.attachment(&attachment_key) else {
            return Err(PlanError::validation(
                path,
                format!(
                    "field '{}' is not available: its storage backend is not configured",
                    field.name
                ),
            ));
        };
        let Some(url_sql) = storage.download_url_sql(spec) else {
            return Err(PlanError::validation(
                path,
                format!(
                    "field '{}' is not available: its storage backend cannot sign a URL",
                    field.name
                ),
            ));
        };

        let mut fields = Vec::new();
        for selected in flatten(&field.selection_set, fragments, vars, Some(&type_name))? {
            let alias = selected
                .alias
                .clone()
                .unwrap_or_else(|| selected.name.clone());
            let fpath = format!("{path}.{alias}");
            if !selected.arguments.is_empty() {
                return Err(unexpected_arg(&fpath, &selected.arguments[0].0));
            }
            let resolved = match selected.name.as_str() {
                "id" => FileRefField::Id,
                "file_name" => FileRefField::FileName,
                "media_type" => FileRefField::MediaType,
                "size" => FileRefField::Size,
                "url" => FileRefField::Url,
                "__typename" => FileRefField::Typename {
                    value: type_name.clone(),
                },
                _ => return Err(field_not_found(&fpath, &selected.name, &type_name)),
            };
            fields.push(FileRefOutput {
                alias,
                field: resolved,
            });
        }

        Ok(FieldValue::FileRef {
            guard: guard.map(Box::new),
            column: db_name.to_string(),
            attachment: attachment_key,
            url_sql,
            fields,
        })
    }

    /// OR of the given permissions' row filters; None when any of them is
    /// unrestricted (or the list is empty).
    pub(crate) fn combined_filter(
        &self,
        ctx: &TableCtx,
        perms: &[&SelectPermission],
        session: &Session,
        path: &str,
    ) -> Result<Option<BoolExp>, PlanError> {
        if perms.is_empty() {
            return Ok(None);
        }
        let filter_ctx = TableCtx {
            entry: ctx.entry,
            info: ctx.info,
            perms: vec![],
            type_name: ctx.type_name.clone(),
        };
        let mut parts = vec![];
        for perm in perms {
            let filter = &perm.filter;
            if filter.is_null() || filter.as_object().is_some_and(|o| o.is_empty()) {
                return Ok(None);
            }
            parts.push(self.parse_bool_exp(filter, &filter_ctx, session, true, path)?);
        }
        Ok(Some(match parts.len() {
            1 => parts.pop().unwrap(),
            _ => BoolExp::Or(parts),
        }))
    }

    pub(crate) fn walk_table_selection(
        &self,
        ctx: &TableCtx,
        selection_set: &SelectionSet<'static, String>,
        fragments: &Fragments,
        vars: &JsonMap<String, Json>,
        session: &Session,
        path: &str,
    ) -> Result<Vec<OutputField>, PlanError> {
        let fields = flatten(selection_set, fragments, vars, Some(&ctx.type_name))?;
        if fields.is_empty() {
            return Err(PlanError::validation(
                path,
                format!("missing selection set for type '{}'", ctx.type_name),
            ));
        }

        let mut out = vec![];
        for field in fields {
            let alias = field.alias.clone().unwrap_or_else(|| field.name.clone());
            let fpath = format!("{path}.selectionSet.{}", field.name);

            if field.name == "__typename" {
                out.push(OutputField {
                    alias,
                    value: FieldValue::Typename {
                        value: ctx.type_name.clone(),
                    },
                });
                continue;
            }

            // Relay: `id` is the global object id; `<rel>_connection`
            // wraps an array relationship.
            if self.relay {
                if field.name == "id" {
                    out.push(OutputField {
                        alias,
                        value: FieldValue::RelayGlobalId {
                            schema: ctx.info.schema.clone(),
                            table: ctx.info.name.clone(),
                            pk: self.pk_typed(ctx),
                        },
                    });
                    continue;
                }
                if let Some(base) = field.name.strip_suffix("_connection")
                    && let Some(rel) = ctx
                        .entry
                        .array_relationships
                        .iter()
                        .find(|r| r.name == base)
                {
                    let (remote_table, join) = self.array_rel_target(ctx, rel, &fpath)?;
                    let Some(remote) = self.table_ctx_by_name(&remote_table, &session.role) else {
                        return Err(field_not_found(&fpath, &field.name, &ctx.type_name));
                    };
                    let conn = self
                        .build_connection(&remote, field, fragments, vars, session, &fpath, join)?;
                    out.push(OutputField {
                        alias,
                        value: FieldValue::NestedConnection {
                            conn: Box::new(conn),
                        },
                    });
                    continue;
                }
            }

            // A declared file column? It is an ordinary column the role must
            // already be allowed to read; what changes is only its shape.
            if let Some(db_name) = ctx
                .column_db_name(&field.name)
                .filter(|c| ctx.column_raw_allowed(c))
                && Self::attachment_of(ctx.entry, &db_name).is_some()
            {
                if !field.arguments.is_empty() {
                    return Err(unexpected_arg(&fpath, &field.arguments[0].0));
                }
                // The same inherited-role guard the plain-column branch below
                // applies. This branch runs first, so leaving it out meant a
                // file column — the one whose value is a signed URL — was the
                // single field that skipped the check.
                let guard = self.inherited_column_guard(ctx, &db_name, session, &fpath)?;
                out.push(OutputField {
                    alias,
                    value: self
                        .file_ref_value(ctx, &db_name, field, fragments, vars, &fpath, guard)?,
                });
                continue;
            }

            // Plain column?
            if let Some(db_name) = ctx
                .column_db_name(&field.name)
                .filter(|c| ctx.column_allowed(c))
            {
                if !field.arguments.is_empty() {
                    return Err(unexpected_arg(&fpath, &field.arguments[0].0));
                }
                let col = ctx.info.column(&db_name).unwrap();
                if let Some(mask) = ctx.column_mask(&db_name) {
                    out.push(OutputField {
                        alias,
                        value: FieldValue::ColumnMasked {
                            column: col.name.clone(),
                            pg_type: col.sql_type().to_string(),
                            mask,
                        },
                    });
                    continue;
                }
                let guard = self.inherited_column_guard(ctx, &db_name, session, &fpath)?;
                out.push(OutputField {
                    alias,
                    value: match guard {
                        Some(guard) => FieldValue::ColumnGuarded {
                            column: col.name.clone(),
                            pg_type: col.sql_type().to_string(),
                            guard,
                        },
                        None => FieldValue::Column {
                            column: col.name.clone(),
                            pg_type: col.sql_type().to_string(),
                        },
                    },
                });
                continue;
            }

            // Object relationship?
            if let Some(rel) = ctx
                .entry
                .object_relationships
                .iter()
                .filter(|_| self.capabilities.relationships)
                .find(|r| r.name == field.name)
            {
                let (remote_table, join) = self.object_rel_target(ctx, rel, &fpath)?;
                let Some(remote) = self.table_ctx_by_name(&remote_table, &session.role) else {
                    return Err(field_not_found(&fpath, &field.name, &ctx.type_name));
                };
                let fields = self.walk_table_selection(
                    &remote,
                    &field.selection_set,
                    fragments,
                    vars,
                    session,
                    &fpath,
                )?;
                let predicate = self.permission_predicate(&remote, session, &fpath)?;
                out.push(OutputField {
                    alias,
                    value: FieldValue::Object {
                        query: SelectQuery {
                            from: FromSource::Table(Table {
                                schema: remote.info.schema.clone(),
                                name: remote.info.name.clone(),
                            }),
                            fields,
                            predicate,
                            order_by: vec![],
                            limit: None,
                            nodes_limit: None,
                            offset: None,
                            distinct_on: vec![],
                            single: true,
                        },
                        join,
                    },
                });
                continue;
            }

            // Array relationship (plain or _aggregate)?
            let (rel_name, aggregate) = match field.name.strip_suffix("_aggregate") {
                Some(base)
                    if self.capabilities.relationships
                        && ctx.entry.array_relationships.iter().any(|r| r.name == base) =>
                {
                    (base.to_string(), true)
                }
                _ => (field.name.clone(), false),
            };
            if let Some(rel) = ctx
                .entry
                .array_relationships
                .iter()
                .filter(|_| self.capabilities.relationships)
                .find(|r| r.name == rel_name)
            {
                let (remote_table, join) = self.array_rel_target(ctx, rel, &fpath)?;
                let Some(remote) = self.table_ctx_by_name(&remote_table, &session.role) else {
                    return Err(field_not_found(&fpath, &field.name, &ctx.type_name));
                };
                if aggregate && !remote.allow_aggregations() {
                    return Err(field_not_found(&fpath, &field.name, &ctx.type_name));
                }
                let kind = if aggregate {
                    RootKind::Aggregate
                } else {
                    RootKind::Select
                };
                let from = FromSource::Table(Table {
                    schema: remote.info.schema.clone(),
                    name: remote.info.name.clone(),
                });
                let query = self
                    .build_select(&remote, kind, from, field, fragments, vars, session, &fpath)?;
                out.push(OutputField {
                    alias,
                    value: FieldValue::Array {
                        query,
                        join,
                        aggregate,
                    },
                });
                continue;
            }

            // Remote relationship? (visible only when the role has a
            // permission on the target remote schema)
            if let Some(rel) = ctx
                .entry
                .remote_relationships
                .iter()
                .find(|r| r.name == field.name)
            {
                let permitted = self.remote_schemas.iter().any(|s| {
                    s.name == rel.remote_schema
                        && s.permissions.iter().any(|p| p.role == session.role)
                });
                if !permitted {
                    return Err(field_not_found(&fpath, &field.name, &ctx.type_name));
                }
                // Remote-relationship fields take no client arguments.
                if let Some((arg, _)) = field.arguments.first() {
                    return Err(PlanError::validation(
                        &fpath,
                        format!("'{}' has no argument named '{arg}'", field.name),
                    ));
                }
                // Hidden columns carry the joining values.
                for col in &rel.donat_fields {
                    let hidden = format!("__rr__{col}");
                    if !out.iter().any(|f: &OutputField| f.alias == hidden)
                        && let Some(info) = ctx.info.column(col)
                    {
                        out.push(OutputField {
                            alias: hidden,
                            value: FieldValue::Column {
                                column: info.name.clone(),
                                pg_type: info.sql_type().to_string(),
                            },
                        });
                    }
                }
                // Build `query($v0: T!) { <root>(arg: $v0, lit: x) {sel} }`.
                let Some((root_field, spec)) =
                    rel.remote_field.as_object().and_then(|m| m.iter().next())
                else {
                    return Err(PlanError::validation(&fpath, "invalid remote_field"));
                };
                let mut var_defs = vec![];
                let mut args_sdl = vec![];
                let mut variables = vec![];
                if let Some(arguments) = spec.get("arguments").and_then(|a| a.as_object()) {
                    for (arg, value) in arguments {
                        let rendered = render_remote_arg(value, ctx, &mut var_defs, &mut variables);
                        args_sdl.push(format!("{arg}: {rendered}"));
                    }
                }
                let selection = render_selection(&field.selection_set, fragments, vars)?;
                let args_part = if args_sdl.is_empty() {
                    String::new()
                } else {
                    format!("({})", args_sdl.join(", "))
                };
                let var_part = if var_defs.is_empty() {
                    String::new()
                } else {
                    format!("({})", var_defs.join(", "))
                };
                let query = format!("query{var_part} {{ {root_field}{args_part} {selection} }}");
                out.push(OutputField {
                    alias,
                    value: FieldValue::RemoteJoin {
                        spec: RemoteJoinSpec {
                            schema: rel.remote_schema.clone(),
                            query,
                            variables,
                            root_field: root_field.clone(),
                        },
                    },
                });
                continue;
            }

            // Computed field?
            if let Some(cf) = ctx
                .entry
                .computed_fields
                .iter()
                .find(|c| c.name == field.name)
            {
                let def = &cf.definition;
                let Some(finfo) = self
                    .catalog
                    .function(def.function.schema(), def.function.name())
                else {
                    return Err(field_not_found(&fpath, &field.name, &ctx.type_name));
                };
                let user_args = field
                    .arguments
                    .iter()
                    .find(|(name, _)| name == "args")
                    .map(|(_, v)| value_to_json(v, vars, &fpath))
                    .transpose()?
                    .and_then(|v| v.as_object().cloned());
                let args =
                    self.computed_field_args(finfo, def, session, user_args.as_ref(), &fpath)?;

                if let Some((rschema, rname)) = &finfo.returns_table {
                    // Table-valued computed field: behaves like an array
                    // relationship, governed by the remote table's perms.
                    let remote_table = QualifiedTable::Qualified {
                        schema: rschema.clone(),
                        name: rname.clone(),
                    };
                    let Some(remote) = self.table_ctx_by_name(&remote_table, &session.role) else {
                        return Err(field_not_found(&fpath, &field.name, &ctx.type_name));
                    };
                    let from = FromSource::RowFunction {
                        schema: finfo.schema.clone(),
                        name: finfo.name.clone(),
                        args,
                    };
                    let query = self.build_select(
                        &remote,
                        RootKind::Select,
                        from,
                        field,
                        fragments,
                        vars,
                        session,
                        &fpath,
                    )?;
                    out.push(OutputField {
                        alias,
                        value: FieldValue::Array {
                            query,
                            join: vec![],
                            aggregate: false,
                        },
                    });
                } else {
                    // Scalar computed field: must be granted in the select
                    // permission's computed_fields list.
                    if !ctx.computed_field_allowed(&field.name) {
                        return Err(field_not_found(&fpath, &field.name, &ctx.type_name));
                    }
                    let granting: Vec<&SelectPermission> = ctx
                        .perms
                        .iter()
                        .copied()
                        .filter(|p| p.computed_fields.iter().any(|c| c == &field.name))
                        .collect();
                    let guard = if ctx.perms.len() > 1 && granting.len() < ctx.perms.len() {
                        self.combined_filter(ctx, &granting, session, &fpath)?
                            .map(Box::new)
                    } else {
                        None
                    };
                    out.push(OutputField {
                        alias,
                        value: FieldValue::ComputedScalar {
                            schema: finfo.schema.clone(),
                            name: finfo.name.clone(),
                            args,
                            guard,
                        },
                    });
                }
                continue;
            }

            return Err(field_not_found(&fpath, &field.name, &ctx.type_name));
        }
        Ok(out)
    }

    fn walk_aggregate_selection(
        &self,
        ctx: &TableCtx,
        selection_set: &SelectionSet<'static, String>,
        fragments: &Fragments,
        vars: &JsonMap<String, Json>,
        session: &Session,
        path: &str,
    ) -> Result<Vec<OutputField>, PlanError> {
        let agg_type_name = format!("{}_aggregate", ctx.type_name);
        let fields = flatten(selection_set, fragments, vars, Some(&agg_type_name))?;
        let mut out = vec![];
        for field in fields {
            let alias = field.alias.clone().unwrap_or_else(|| field.name.clone());
            let fpath = format!("{path}.selectionSet.{}", field.name);
            match field.name.as_str() {
                "__typename" => out.push(OutputField {
                    alias,
                    value: FieldValue::Typename {
                        value: agg_type_name.clone(),
                    },
                }),
                "aggregate" => {
                    let aggs = self.parse_aggregate_fields(
                        ctx,
                        &field.selection_set,
                        fragments,
                        vars,
                        session,
                        &fpath,
                    )?;
                    out.push(OutputField {
                        alias,
                        value: FieldValue::Aggregate { fields: aggs },
                    });
                }
                "nodes" => {
                    let nodes = self.walk_table_selection(
                        ctx,
                        &field.selection_set,
                        fragments,
                        vars,
                        session,
                        &fpath,
                    )?;
                    out.push(OutputField {
                        alias,
                        value: FieldValue::Nodes { fields: nodes },
                    });
                }
                other => return Err(field_not_found(&fpath, other, &agg_type_name)),
            }
        }
        Ok(out)
    }

    fn parse_aggregate_fields(
        &self,
        ctx: &TableCtx<'a>,
        selection_set: &SelectionSet<'static, String>,
        fragments: &Fragments,
        vars: &JsonMap<String, Json>,
        session: &Session,
        path: &str,
    ) -> Result<Vec<AggregateField>, PlanError> {
        let fields = flatten(selection_set, fragments, vars, None)?;
        let mut out = vec![];
        for field in fields {
            let alias = field.alias.clone().unwrap_or_else(|| field.name.clone());
            let fpath = format!("{path}.selectionSet.{}", field.name);
            match field.name.as_str() {
                "__typename" => out.push(AggregateField {
                    alias,
                    op: AggregateOp::Typename {
                        value: format!("{}_aggregate_fields", ctx.type_name),
                    },
                }),
                "count" => {
                    let mut distinct = false;
                    let mut columns = vec![];
                    for (arg, value) in &field.arguments {
                        let value = value_to_json(value, vars, &fpath)?;
                        match arg.as_str() {
                            "distinct" => distinct = value.as_bool().unwrap_or(false),
                            "columns" => {
                                // Donat omits the columns arg from count for
                                // roles with no selectable columns.
                                if !ctx.any_column_allowed() {
                                    return Err(PlanError::validation(
                                        &fpath,
                                        "'count' has no argument named 'columns'",
                                    ));
                                }
                                columns = parse_columns_arg(&value, ctx, &fpath)?;
                            }
                            other => return Err(unexpected_arg(&fpath, other)),
                        }
                    }
                    out.push(AggregateField {
                        alias,
                        op: AggregateOp::Count { distinct, columns },
                    });
                }
                op if AGGREGATE_COLUMN_OPS.contains(&op) => {
                    // Roles with no selectable columns get no column-op
                    // fields in <table>_aggregate_fields at all.
                    if !ctx.any_column_allowed() {
                        return Err(field_not_found(
                            &fpath,
                            op,
                            &format!("{}_aggregate_fields", ctx.type_name),
                        ));
                    }
                    let cols = flatten(&field.selection_set, fragments, vars, None)?;
                    let mut columns = vec![];
                    for col_field in cols {
                        let col_alias = col_field
                            .alias
                            .clone()
                            .unwrap_or_else(|| col_field.name.clone());
                        let Some(db_name) = ctx
                            .column_db_name(&col_field.name)
                            .filter(|c| ctx.column_raw_allowed(c))
                        else {
                            return Err(field_not_found(&fpath, &col_field.name, &ctx.type_name));
                        };
                        let info = ctx.info.column(&db_name).unwrap();
                        let granting = ctx.granting_perms(&db_name);
                        let guard = if ctx.perms.len() > 1 && granting.len() < ctx.perms.len() {
                            self.combined_filter(ctx, &granting, session, &fpath)?
                        } else {
                            None
                        };
                        columns.push(AggregateColumn {
                            alias: col_alias,
                            column: info.name.clone(),
                            pg_type: info.sql_type().to_string(),
                            guard,
                        });
                    }
                    out.push(AggregateField {
                        alias,
                        op: AggregateOp::ColumnOp {
                            op: op.to_string(),
                            columns,
                        },
                    });
                }
                other => {
                    return Err(field_not_found(&fpath, other, "aggregate fields"));
                }
            }
        }
        Ok(out)
    }

    fn parse_order_by(
        &self,
        value: &Json,
        ctx: &TableCtx,
        session: &Session,
        path: &str,
    ) -> Result<Vec<OrderBy>, PlanError> {
        let items: Vec<&Json> = match value {
            Json::Array(items) => items.iter().collect(),
            other => vec![other],
        };
        let mut out = vec![];
        for item in items {
            let Json::Object(map) = item else {
                return Err(PlanError::validation(path, "expected an order_by object"));
            };
            for (key, dir_value) in map {
                if let Some(db_key) = ctx
                    .column_db_name(key)
                    .filter(|c| ctx.column_raw_allowed(c))
                {
                    let (direction, nulls) = parse_order_direction(dir_value, path)?;
                    out.push(OrderBy {
                        target: OrderByTarget::Column(db_key),
                        direction,
                        nulls,
                    });
                    continue;
                }

                // Aggregate over an array relationship?
                if let Some(base) = key.strip_suffix("_aggregate")
                    && let Some(rel) = ctx
                        .entry
                        .array_relationships
                        .iter()
                        .filter(|_| self.capabilities.relationships)
                        .find(|r| r.name == base)
                {
                    let (remote_table, join) = self.array_rel_target(ctx, rel, path)?;
                    let Some(remote) = self.table_ctx_by_name(&remote_table, &session.role) else {
                        return Err(field_not_found(path, key, &ctx.type_name));
                    };
                    let predicate = self
                        .permission_predicate(&remote, session, path)?
                        .map(Box::new);
                    let Json::Object(inner) = dir_value else {
                        return Err(PlanError::validation(path, "expected an order_by object"));
                    };
                    let remote_ir_table = Table {
                        schema: remote.info.schema.clone(),
                        name: remote.info.name.clone(),
                    };
                    for (agg, agg_value) in inner {
                        if agg == "count" {
                            let (direction, nulls) = parse_order_direction(agg_value, path)?;
                            out.push(OrderBy {
                                target: OrderByTarget::RelationshipAggregate {
                                    table: remote_ir_table.clone(),
                                    join: join.clone(),
                                    function: "count".into(),
                                    column: None,
                                    predicate: predicate.clone(),
                                },
                                direction,
                                nulls,
                            });
                        } else {
                            // The function name is rendered into SQL
                            // verbatim by sqlgen, so it must be one of the
                            // fixed column-aggregate ops — never arbitrary
                            // input.
                            if !AGGREGATE_COLUMN_OPS.contains(&agg.as_str()) {
                                return Err(field_not_found(
                                    path,
                                    agg,
                                    &format!("{}_aggregate_order_by", remote.type_name),
                                ));
                            }
                            let Json::Object(cols) = agg_value else {
                                return Err(PlanError::validation(
                                    path,
                                    "expected an order_by object",
                                ));
                            };
                            for (col, dir_value) in cols {
                                let Some(db_col) = remote
                                    .column_db_name(col)
                                    .filter(|c| remote.column_raw_allowed(c))
                                else {
                                    return Err(field_not_found(path, col, &remote.type_name));
                                };
                                let (direction, nulls) = parse_order_direction(dir_value, path)?;
                                out.push(OrderBy {
                                    target: OrderByTarget::RelationshipAggregate {
                                        table: remote_ir_table.clone(),
                                        join: join.clone(),
                                        function: agg.clone(),
                                        column: Some(db_col),
                                        predicate: predicate.clone(),
                                    },
                                    direction,
                                    nulls,
                                });
                            }
                        }
                    }
                    continue;
                }

                if let Some(rel) = ctx
                    .entry
                    .object_relationships
                    .iter()
                    .filter(|_| self.capabilities.relationships)
                    .find(|r| r.name == *key)
                {
                    let (remote_table, join) = self.object_rel_target(ctx, rel, path)?;
                    let Some(remote) = self.table_ctx_by_name(&remote_table, &session.role) else {
                        return Err(field_not_found(path, key, &ctx.type_name));
                    };
                    let predicate = self
                        .permission_predicate(&remote, session, path)?
                        .map(Box::new);
                    let Json::Object(inner) = dir_value else {
                        return Err(PlanError::validation(path, "expected an order_by object"));
                    };
                    for (col, dir_value) in inner {
                        let Some(db_col) = remote
                            .column_db_name(col)
                            .filter(|c| remote.column_raw_allowed(c))
                        else {
                            return Err(field_not_found(path, col, &remote.type_name));
                        };
                        let (direction, nulls) = parse_order_direction(dir_value, path)?;
                        out.push(OrderBy {
                            target: OrderByTarget::Relationship {
                                table: Table {
                                    schema: remote.info.schema.clone(),
                                    name: remote.info.name.clone(),
                                },
                                join: join.clone(),
                                column: db_col,
                                predicate: predicate.clone(),
                            },
                            direction,
                            nulls,
                        });
                    }
                } else {
                    return Err(field_not_found(path, key, &ctx.type_name));
                }
            }
        }
        Ok(out)
    }

    /// Resolve an object relationship to (remote table, join pairs).
    pub(crate) fn object_rel_target(
        &self,
        ctx: &TableCtx,
        rel: &donat_metadata::ObjectRelationship,
        path: &str,
    ) -> Result<(QualifiedTable, Vec<(String, String)>), PlanError> {
        if let Some(manual) = &rel.using.manual_configuration {
            let join = manual
                .column_mapping
                .iter()
                .map(|(l, r)| (l.clone(), r.clone()))
                .collect();
            return Ok((manual.remote_table.clone(), join));
        }
        if let Some(fk_cols) = &rel.using.foreign_key_constraint_on {
            let cols: Vec<String> = match fk_cols {
                donat_metadata::ObjRelFkColumns::Single(c) => vec![c.clone()],
                donat_metadata::ObjRelFkColumns::Multiple(cs) => cs.clone(),
                donat_metadata::ObjRelFkColumns::Remote(remote) => {
                    return self.remote_fk_object_rel_target(ctx, remote, rel, path);
                }
            };
            let fk = ctx
                .info
                .foreign_keys
                .iter()
                .find(|fk| {
                    fk.column_mapping.len() == cols.len()
                        && cols.iter().all(|c| fk.column_mapping.contains_key(c))
                })
                .ok_or_else(|| {
                    PlanError::validation(
                        path,
                        format!(
                            "no foreign key constraint on ({}) for relationship '{}'",
                            cols.join(", "),
                            rel.name
                        ),
                    )
                })?;
            let join = fk
                .column_mapping
                .iter()
                .map(|(l, r)| (l.clone(), r.clone()))
                .collect();
            return Ok((
                QualifiedTable::Qualified {
                    schema: fk.referenced_schema.clone(),
                    name: fk.referenced_table.clone(),
                },
                join,
            ));
        }
        Err(PlanError::validation(
            path,
            format!("relationship '{}' has no using clause", rel.name),
        ))
    }

    fn remote_fk_object_rel_target(
        &self,
        ctx: &TableCtx,
        remote: &donat_metadata::ArrRelFkConstraint,
        rel: &donat_metadata::ObjectRelationship,
        path: &str,
    ) -> Result<(QualifiedTable, Vec<(String, String)>), PlanError> {
        let remote_table = remote.table.clone();
        let mut fk_cols: Vec<String> = vec![];
        if let Some(c) = &remote.column {
            fk_cols.push(c.clone());
        }
        if let Some(cs) = &remote.columns {
            fk_cols.extend(cs.iter().cloned());
        }
        let remote_info = self
            .catalog
            .table(remote_table.schema(), remote_table.name())
            .ok_or_else(|| {
                PlanError::validation(
                    path,
                    format!(
                        "table '{remote_table}' not found for relationship '{}'",
                        rel.name
                    ),
                )
            })?;
        let fk = remote_info
            .foreign_keys
            .iter()
            .find(|fk| {
                fk.referenced_schema == ctx.entry.table.schema()
                    && fk.referenced_table == ctx.entry.table.name()
                    && fk.column_mapping.len() == fk_cols.len()
                    && fk_cols.iter().all(|c| fk.column_mapping.contains_key(c))
            })
            .ok_or_else(|| {
                PlanError::validation(
                    path,
                    format!(
                        "no foreign key from '{remote_table}' on ({}) to '{}' for relationship '{}'",
                        fk_cols.join(", "),
                        ctx.entry.table,
                        rel.name
                    ),
                )
            })?;
        let join = fk
            .column_mapping
            .iter()
            .map(|(remote_col, local_col)| (local_col.clone(), remote_col.clone()))
            .collect();
        Ok((remote_table, join))
    }

    /// Resolve an array relationship to (remote table, join pairs);
    /// join pairs are (local column, remote column).
    fn array_rel_target(
        &self,
        ctx: &TableCtx,
        rel: &donat_metadata::ArrayRelationship,
        path: &str,
    ) -> Result<(QualifiedTable, Vec<(String, String)>), PlanError> {
        if let Some(manual) = &rel.using.manual_configuration {
            let join = manual
                .column_mapping
                .iter()
                .map(|(l, r)| (l.clone(), r.clone()))
                .collect();
            return Ok((manual.remote_table.clone(), join));
        }
        if let Some(fk) = &rel.using.foreign_key_constraint_on {
            let remote_table = fk.table.clone();
            let mut fk_cols: Vec<String> = vec![];
            if let Some(c) = &fk.column {
                fk_cols.push(c.clone());
            }
            if let Some(cs) = &fk.columns {
                fk_cols.extend(cs.iter().cloned());
            }
            let remote_info = self
                .catalog
                .table(remote_table.schema(), remote_table.name())
                .ok_or_else(|| {
                    PlanError::validation(
                        path,
                        format!(
                            "table '{remote_table}' not found for relationship '{}'",
                            rel.name
                        ),
                    )
                })?;
            let constraint = remote_info
                .foreign_keys
                .iter()
                .find(|c| {
                    c.referenced_schema == ctx.info.schema
                        && c.referenced_table == ctx.info.name
                        && c.column_mapping.len() == fk_cols.len()
                        && fk_cols.iter().all(|col| c.column_mapping.contains_key(col))
                })
                .ok_or_else(|| {
                    PlanError::validation(
                        path,
                        format!(
                            "no foreign key constraint on {remote_table}({}) for relationship '{}'",
                            fk_cols.join(", "),
                            rel.name
                        ),
                    )
                })?;
            // FK lives on the remote table: remote col -> our col.
            let join = constraint
                .column_mapping
                .iter()
                .map(|(remote_col, our_col)| (our_col.clone(), remote_col.clone()))
                .collect();
            return Ok((remote_table, join));
        }
        Err(PlanError::validation(
            path,
            format!("relationship '{}' has no using clause", rel.name),
        ))
    }
}

/// Render a remote-relationship argument value as a GraphQL literal,
/// turning "$column" strings into typed variables bound to hidden row
/// columns.
fn render_remote_arg(
    value: &Json,
    ctx: &TableCtx,
    var_defs: &mut Vec<String>,
    variables: &mut Vec<(String, String)>,
) -> String {
    match value {
        Json::String(s) if s.starts_with('$') => {
            let col = s.trim_start_matches('$');
            let pg_type = ctx
                .info
                .column(col)
                .map(|c| c.pg_type.as_str())
                .unwrap_or("text");
            let gql_type = match pg_type {
                "int2" | "int4" | "int8" => "Int!",
                "bool" => "Boolean!",
                _ => "String!",
            };
            let var = format!("v{}", variables.len());
            var_defs.push(format!("${var}: {gql_type}"));
            variables.push((var.clone(), format!("__rr__{col}")));
            format!("${var}")
        }
        Json::String(s) => format!("{:?}", s),
        Json::Object(map) => {
            let inner: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{k}: {}", render_remote_arg(v, ctx, var_defs, variables)))
                .collect();
            format!("{{{}}}", inner.join(", "))
        }
        Json::Array(items) => {
            let inner: Vec<String> = items
                .iter()
                .map(|v| render_remote_arg(v, ctx, var_defs, variables))
                .collect();
            format!("[{}]", inner.join(", "))
        }
        other => other.to_string(),
    }
}

/// Render a selection set back to GraphQL text (fragments expanded).
pub(crate) fn render_selection(
    set: &SelectionSet<'static, String>,
    fragments: &Fragments,
    vars: &JsonMap<String, Json>,
) -> Result<String, PlanError> {
    let fields = flatten(set, fragments, vars, None)?;
    let mut parts = vec![];
    for f in fields {
        let alias = match &f.alias {
            Some(a) => format!("{a}: "),
            None => String::new(),
        };
        let args = if f.arguments.is_empty() {
            String::new()
        } else {
            let rendered: Vec<String> = f
                .arguments
                .iter()
                .map(|(n, v)| format!("{n}: {v}"))
                .collect();
            format!("({})", rendered.join(", "))
        };
        let sub = if f.selection_set.items.is_empty() {
            String::new()
        } else {
            format!(" {}", render_selection(&f.selection_set, fragments, vars)?)
        };
        parts.push(format!("{alias}{}{args}{sub}", f.name));
    }
    Ok(format!("{{ {} }}", parts.join(" ")))
}

/// All session variables as the json object Donat passes to
/// session-aware SQL functions.
pub(crate) fn session_json(session: &Session) -> String {
    let map: JsonMap<String, Json> = session
        .vars
        .iter()
        .map(|(k, v)| (k.clone(), Json::String(v.clone())))
        .collect();
    Json::Object(map).to_string()
}

impl<'a> Planner<'a> {
    fn pk_typed(&self, ctx: &TableCtx<'a>) -> Vec<(String, String)> {
        ctx.info
            .primary_key
            .iter()
            .filter_map(|c| {
                ctx.info
                    .column(c)
                    .map(|info| (c.clone(), info.sql_type().to_string()))
            })
            .collect()
    }

    /// Relay roots: `<base>_connection` and `node(id:)`.
    fn plan_relay_root(
        &self,
        field: &GqlField<'static, String>,
        fragments: &Fragments,
        vars: &JsonMap<String, Json>,
        session: &Session,
        path: &str,
    ) -> Result<Option<RootField>, PlanError> {
        let alias = field.alias.clone().unwrap_or_else(|| field.name.clone());

        if field.name == "node" {
            let id_value = field
                .arguments
                .iter()
                .find(|(n, _)| n == "id")
                .map(|(_, v)| value_to_json(v, vars, path))
                .transpose()?
                .and_then(|v| v.as_str().map(str::to_string))
                .ok_or_else(|| PlanError::validation(path, "expecting an id"))?;
            use base64::Engine as _;
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(id_value.as_bytes())
                .ok()
                .and_then(|b| serde_json::from_slice::<Json>(&b).ok())
                .and_then(|v| v.as_array().cloned())
                .ok_or_else(|| PlanError::validation(path, "invalid node id"))?;
            if decoded.len() < 4 {
                return Err(PlanError::validation(path, "invalid node id"));
            }
            let schema = decoded[1].as_str().unwrap_or_default().to_string();
            let table_name = decoded[2].as_str().unwrap_or_default().to_string();
            let table = QualifiedTable::Qualified {
                schema: schema.clone(),
                name: table_name.clone(),
            };
            let Some(ctx) = self.table_ctx_by_name(&table, &session.role) else {
                return Ok(Some(RootField::Select {
                    alias,
                    query: SelectQuery {
                        from: FromSource::Table(Table {
                            schema: "pg_catalog".into(),
                            name: "pg_class".into(),
                        }),
                        fields: vec![],
                        predicate: Some(BoolExp::Or(vec![])),
                        order_by: vec![],
                        limit: Some(0),
                        nodes_limit: None,
                        offset: None,
                        distinct_on: vec![],
                        single: true,
                    },
                }));
            };
            let mut predicates = vec![];
            for (i, (col, pg_type)) in self.pk_typed(&ctx).iter().enumerate() {
                let value = decoded.get(3 + i).cloned().unwrap_or(Json::Null);
                predicates.push(BoolExp::Compare {
                    column: col.clone(),
                    pg_type: pg_type.clone(),
                    op: CompareOp::Eq(Scalar::Json(value)),
                });
            }
            if let Some(perm) = self.permission_predicate(&ctx, session, path)? {
                predicates.push(perm);
            }
            let fields = self.walk_table_selection(
                &ctx,
                &field.selection_set,
                fragments,
                vars,
                session,
                path,
            )?;
            return Ok(Some(RootField::Select {
                alias,
                query: SelectQuery {
                    from: FromSource::Table(Table {
                        schema: ctx.info.schema.clone(),
                        name: ctx.info.name.clone(),
                    }),
                    fields,
                    predicate: Some(BoolExp::And(predicates)),
                    order_by: vec![],
                    limit: None,
                    nodes_limit: None,
                    offset: None,
                    distinct_on: vec![],
                    single: true,
                },
            }));
        }

        let Some(base) = field.name.strip_suffix("_connection") else {
            return Ok(None);
        };
        // Resolve the base name through the normal select roots.
        let Some(&(RootKind::Select, RootSource::Table(idx))) = self.roots.get(base) else {
            return Ok(None);
        };
        let Some(ctx) = self.table_ctx(idx, &session.role) else {
            return Ok(None);
        };
        let conn = self.build_connection(&ctx, field, fragments, vars, session, path, vec![])?;
        Ok(Some(RootField::Connection { alias, conn }))
    }

    #[allow(clippy::too_many_arguments)]
    fn build_connection(
        &self,
        ctx: &TableCtx<'a>,
        field: &GqlField<'static, String>,
        fragments: &Fragments,
        vars: &JsonMap<String, Json>,
        session: &Session,
        path: &str,
        join: Vec<(String, String)>,
    ) -> Result<Connection, PlanError> {
        // Connection-level selection: pageInfo / edges / __typename.
        let mut conn_fields = vec![];
        let mut node_fields: Vec<OutputField> = vec![];
        let conn_type = format!("{}Connection", ctx.type_name);
        for sub in flatten(&field.selection_set, fragments, vars, None)? {
            let sub_alias = sub.alias.clone().unwrap_or_else(|| sub.name.clone());
            match sub.name.as_str() {
                "__typename" => conn_fields.push(ConnectionField::Typename {
                    alias: sub_alias,
                    value: conn_type.clone(),
                }),
                "pageInfo" => {
                    let mut infos = vec![];
                    for pf in flatten(&sub.selection_set, fragments, vars, None)? {
                        let pa = pf.alias.clone().unwrap_or_else(|| pf.name.clone());
                        infos.push((pa, pf.name.clone()));
                    }
                    conn_fields.push(ConnectionField::PageInfo {
                        alias: sub_alias,
                        fields: infos,
                    });
                }
                "edges" => {
                    let mut edge_fields = vec![];
                    for ef in flatten(&sub.selection_set, fragments, vars, None)? {
                        let ea = ef.alias.clone().unwrap_or_else(|| ef.name.clone());
                        match ef.name.as_str() {
                            "cursor" => edge_fields.push(EdgeField::Cursor { alias: ea }),
                            "node" => {
                                node_fields = self.walk_table_selection(
                                    ctx,
                                    &ef.selection_set,
                                    fragments,
                                    vars,
                                    session,
                                    path,
                                )?;
                                edge_fields.push(EdgeField::Node { alias: ea });
                            }
                            "__typename" => edge_fields.push(EdgeField::Typename {
                                alias: ea,
                                value: format!("{}Edge", ctx.type_name),
                            }),
                            other => {
                                return Err(field_not_found(path, other, "edges"));
                            }
                        }
                    }
                    conn_fields.push(ConnectionField::Edges {
                        alias: sub_alias,
                        fields: edge_fields,
                    });
                }
                other => return Err(field_not_found(path, other, &conn_type)),
            }
        }

        // Row-source arguments (where/order_by/...); relay pagination args
        // (first/after/last/before) are not supported yet.
        let from = FromSource::Table(Table {
            schema: ctx.info.schema.clone(),
            name: ctx.info.name.clone(),
        });
        let mut user_where = None;
        let mut order_by = vec![];
        let mut limit = None;
        let mut first = None;
        let mut last = None;
        let mut after = None;
        let mut before = None;
        for (arg_name, arg_value) in &field.arguments {
            let value = value_to_json(arg_value, vars, path)?;
            match arg_name.as_str() {
                "where" => {
                    user_where = Some(self.parse_bool_exp(&value, ctx, session, false, path)?);
                }
                "order_by" => order_by = self.parse_order_by(&value, ctx, session, path)?,
                "first" => first = value.as_u64(),
                "last" => last = value.as_u64(),
                "after" => after = value.as_str().map(str::to_string),
                "before" => before = value.as_str().map(str::to_string),
                other => return Err(unexpected_arg(path, other)),
            }
        }
        let mut predicates = vec![];
        if let Some(w) = user_where {
            predicates.push(w);
        }
        // Cursor predicates: pk beyond the decoded cursor value.
        let decode_cursor = |raw: &str| -> Result<Json, PlanError> {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD
                .decode(raw.as_bytes())
                .ok()
                .and_then(|b| serde_json::from_slice::<Json>(&b).ok())
                .ok_or_else(|| PlanError::validation(path, "invalid cursor"))
        };
        let pk = self.pk_typed(ctx);
        if let Some(raw) = &after {
            let cursor = decode_cursor(raw)?;
            for (col, pg_type) in &pk {
                if let Some(v) = cursor.get(col) {
                    predicates.push(BoolExp::Compare {
                        column: col.clone(),
                        pg_type: pg_type.clone(),
                        op: CompareOp::Gt(Scalar::Json(v.clone())),
                    });
                }
            }
        }
        if let Some(raw) = &before {
            let cursor = decode_cursor(raw)?;
            for (col, pg_type) in &pk {
                if let Some(v) = cursor.get(col) {
                    predicates.push(BoolExp::Compare {
                        column: col.clone(),
                        pg_type: pg_type.clone(),
                        op: CompareOp::Lt(Scalar::Json(v.clone())),
                    });
                }
            }
        }
        let page = match (first, last) {
            (Some(size), _) => Some(RelayPage {
                size,
                backward: false,
                has_other_side: after.is_some(),
            }),
            (None, Some(size)) => Some(RelayPage {
                size,
                backward: true,
                has_other_side: before.is_some(),
            }),
            _ => None,
        };
        if let Some(p) = self.permission_predicate(ctx, session, path)? {
            predicates.push(p);
        }
        let predicate = match predicates.len() {
            0 => None,
            1 => predicates.pop(),
            _ => Some(BoolExp::And(predicates)),
        };
        if let Some(perm_limit) = ctx.select_perm_limit() {
            limit = Some(limit.map_or(perm_limit, |l: u64| l.min(perm_limit)));
        }

        Ok(Connection {
            query: SelectQuery {
                from,
                fields: node_fields,
                predicate,
                order_by,
                limit,
                nodes_limit: None,
                offset: None,
                distinct_on: vec![],
                single: false,
            },
            join,
            pk,
            schema: ctx.info.schema.clone(),
            table: ctx.info.name.clone(),
            fields: conn_fields,
            page,
        })
    }
}

fn op_name<'o>(op: &'o OperationDefinition<'static, String>) -> Option<&'o str> {
    match op {
        OperationDefinition::Query(q) => q.name.as_deref(),
        OperationDefinition::Mutation(m) => m.name.as_deref(),
        OperationDefinition::Subscription(s) => s.name.as_deref(),
        OperationDefinition::SelectionSet(_) => None,
    }
}

/// The column-aggregate functions (i.e. every aggregate except `count`).
/// Single source of truth for both `_aggregate_fields` selection and
/// `order_by` over a relationship aggregate — the function name reaches SQL
/// verbatim, so it must never be taken from unvalidated input.
pub(crate) const AGGREGATE_COLUMN_OPS: &[&str] = &[
    "sum",
    "avg",
    "max",
    "min",
    "stddev",
    "stddev_samp",
    "stddev_pop",
    "variance",
    "var_samp",
    "var_pop",
];

/// Whether an update permission admits writing this database column.
///
/// The one reading of "which columns may this role update", shared by the
/// update path and by the `DO UPDATE` branch of an upsert — which is an update
/// written through an insert and is held to the same list.
pub(crate) fn update_permits_column(
    permission: &donat_metadata::UpdatePermission,
    column: &str,
) -> bool {
    match &permission.columns {
        Columns::Star => true,
        Columns::List(columns) => columns.iter().any(|allowed| allowed == column),
    }
}

pub(crate) fn field_not_found(path: &str, field: &str, type_name: &str) -> PlanError {
    PlanError::validation(
        path,
        format!("field '{field}' not found in type: '{type_name}'"),
    )
}

pub(crate) fn unexpected_arg(path: &str, arg: &str) -> PlanError {
    PlanError::validation(path, format!("unexpected argument: \"{arg}\""))
}

pub(crate) fn parse_non_negative(value: &Json, path: &str, what: &str) -> Result<u64, PlanError> {
    value.as_u64().ok_or_else(|| {
        PlanError::validation(path, format!("expects a non-negative integer for {what}"))
    })
}

/// `distinct_on` / `count(columns:)`: single enum or list of enums.
fn parse_columns_arg(value: &Json, ctx: &TableCtx, path: &str) -> Result<Vec<String>, PlanError> {
    let raw: Vec<&Json> = match value {
        Json::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    let mut out = vec![];
    for item in raw {
        let Some(name) = item.as_str() else {
            return Err(PlanError::validation(path, "expected a column name"));
        };
        let Some(db_name) = ctx
            .column_db_name(name)
            .filter(|c| ctx.column_raw_allowed(c))
        else {
            return Err(field_not_found(path, name, &ctx.type_name));
        };
        out.push(db_name);
    }
    Ok(out)
}

fn parse_order_direction(
    value: &Json,
    path: &str,
) -> Result<(OrderDirection, NullsOrder), PlanError> {
    let Some(s) = value.as_str() else {
        return Err(PlanError::validation(
            path,
            "expected an order_by direction",
        ));
    };
    let res = match s {
        "asc" => (OrderDirection::Asc, NullsOrder::Last),
        "asc_nulls_first" => (OrderDirection::Asc, NullsOrder::First),
        "asc_nulls_last" => (OrderDirection::Asc, NullsOrder::Last),
        "desc" => (OrderDirection::Desc, NullsOrder::First),
        "desc_nulls_first" => (OrderDirection::Desc, NullsOrder::First),
        "desc_nulls_last" => (OrderDirection::Desc, NullsOrder::Last),
        other => {
            return Err(PlanError::validation(
                path,
                format!("unexpected value \"{other}\" for enum: 'order_by'"),
            ));
        }
    };
    Ok(res)
}

/// The variables an operation runs with: the ones the request gave, then the
/// default of each one it left out, then null for each nullable one that has
/// no default.
///
/// A variable declared without `!` may be left out of a request, and is null
/// when it is. Only a variable the operation declares as required, or does
/// not declare at all, has no value: that one is refused where it is used.
pub(crate) fn effective_variables(
    variables: &JsonMap<String, Json>,
    definitions: &[graphql_parser::query::VariableDefinition<'static, String>],
) -> Result<JsonMap<String, Json>, PlanError> {
    let mut vars = variables.clone();
    for definition in definitions {
        if vars.contains_key(&definition.name) {
            continue;
        }
        if let Some(default) = &definition.default_value {
            vars.insert(definition.name.clone(), value_to_json(default, &vars, "$")?);
        } else if !matches!(
            definition.var_type,
            graphql_parser::query::Type::NonNullType(_)
        ) {
            vars.insert(definition.name.clone(), Json::Null);
        }
    }
    Ok(vars)
}

/// Resolve a GraphQL value to JSON, substituting variables.
pub(crate) fn value_to_json(
    value: &GqlValue<'static, String>,
    vars: &JsonMap<String, Json>,
    path: &str,
) -> Result<Json, PlanError> {
    Ok(match value {
        GqlValue::Variable(name) => vars.get(name).cloned().ok_or_else(|| {
            PlanError::validation(
                path,
                format!("expecting a value for non-nullable variable: \"{name}\""),
            )
        })?,
        GqlValue::Int(n) => Json::from(n.as_i64().unwrap_or_default()),
        GqlValue::Float(f) => serde_json::Number::from_f64(*f)
            .map(Json::Number)
            .unwrap_or(Json::Null),
        GqlValue::String(s) => Json::String(s.clone()),
        GqlValue::Boolean(b) => Json::Bool(*b),
        GqlValue::Null => Json::Null,
        GqlValue::Enum(e) => Json::String(e.clone()),
        GqlValue::List(items) => Json::Array(
            items
                .iter()
                .map(|v| value_to_json(v, vars, path))
                .collect::<Result<_, _>>()?,
        ),
        GqlValue::Object(map) => {
            let mut out = JsonMap::new();
            for (k, v) in map {
                out.insert(k.clone(), value_to_json(v, vars, path)?);
            }
            Json::Object(out)
        }
    })
}

/// Flatten a selection set: resolve fragment spreads and inline fragments,
/// apply @include/@skip. `type_name` checks fragment type conditions when
/// known.
pub(crate) fn flatten<'s>(
    selection_set: &'s SelectionSet<'static, String>,
    fragments: &Fragments<'s>,
    vars: &JsonMap<String, Json>,
    type_name: Option<&str>,
) -> Result<Vec<&'s GqlField<'static, String>>, PlanError> {
    let mut out = vec![];
    flatten_into(selection_set, fragments, vars, type_name, &mut out)?;
    Ok(out)
}

pub(crate) fn flatten_into<'s>(
    selection_set: &'s SelectionSet<'static, String>,
    fragments: &Fragments<'s>,
    vars: &JsonMap<String, Json>,
    type_name: Option<&str>,
    out: &mut Vec<&'s GqlField<'static, String>>,
) -> Result<(), PlanError> {
    for selection in &selection_set.items {
        match selection {
            Selection::Field(f) => {
                if directives_include(&f.directives, vars)? {
                    out.push(f);
                }
            }
            Selection::FragmentSpread(spread) => {
                if !directives_include(&spread.directives, vars)? {
                    continue;
                }
                let fragment = fragments.get(&spread.fragment_name).ok_or_else(|| {
                    PlanError::validation(
                        "$",
                        format!("fragment \"{}\" not found", spread.fragment_name),
                    )
                })?;
                let graphql_parser::query::TypeCondition::On(on) = &fragment.type_condition;
                if let Some(tn) = type_name
                    && on != tn
                {
                    return Err(PlanError::validation(
                        "$",
                        format!(
                            "fragment \"{}\" is defined on '{on}', not '{tn}'",
                            spread.fragment_name
                        ),
                    ));
                }
                flatten_into(&fragment.selection_set, fragments, vars, type_name, out)?;
            }
            Selection::InlineFragment(inline) => {
                if !directives_include(&inline.directives, vars)? {
                    continue;
                }
                if let (Some(graphql_parser::query::TypeCondition::On(on)), Some(tn)) =
                    (&inline.type_condition, type_name)
                    && on != tn
                {
                    continue;
                }
                flatten_into(&inline.selection_set, fragments, vars, type_name, out)?;
            }
        }
    }
    Ok(())
}

fn directives_include(
    directives: &[graphql_parser::query::Directive<'static, String>],
    vars: &JsonMap<String, Json>,
) -> Result<bool, PlanError> {
    for d in directives {
        let arg = d
            .arguments
            .iter()
            .find(|(name, _)| name == "if")
            .map(|(_, v)| value_to_json(v, vars, "$"))
            .transpose()?
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        match d.name.as_str() {
            "include" if !arg => return Ok(false),
            "skip" if arg => return Ok(false),
            _ => {}
        }
    }
    Ok(true)
}

#[cfg(test)]
mod capability_source_tests {
    use super::*;

    #[test]
    fn planner_uses_named_default_source_capabilities() {
        let metadata: Metadata = serde_json::from_value(serde_json::json!({
            "version": 3,
            "sources": [
                { "name": "primary", "kind": "postgres", "configuration": {}, "tables": [] },
                { "name": "default", "kind": "clickhouse", "configuration": {}, "tables": [] }
            ]
        }))
        .unwrap();
        let catalog = Catalog::default();
        let planner = Planner::new(&metadata, &catalog);
        assert!(!planner.capabilities.mutations);
        assert!(!planner.capabilities.relay);
    }
}
