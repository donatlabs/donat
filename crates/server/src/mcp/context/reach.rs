//! Which tables a saved query reaches, and which columns of each it names.
//!
//! A walk over the saved document and the metadata, executing nothing. A root
//! field is matched against the root-field names of every tracked table; a
//! nested field is a relationship of the table it is selected on, and the walk
//! continues into the table it leads to, or it is a column. What comes out is
//! the same for every role: which of it one role may see is decided against
//! that role's permissions, by the caller.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use donat_catalog::Catalog;
use donat_metadata::{Metadata, QualifiedTable, Source, TableEntry};
use graphql_parser::query::{
    Definition, Field, FragmentDefinition, OperationDefinition, Selection, SelectionSet,
};

/// A tracked table, by its place in the metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct TableRef {
    pub(super) source: usize,
    pub(super) table: usize,
}

/// What the selection under a root or a relationship field looks like.
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// The rows themselves: columns and relationships.
    Rows,
    /// `aggregate { ... }` and `nodes { ... }`.
    Aggregate,
    /// `affected_rows` and `returning { ... }`.
    MutationResponse,
}

/// How deep a selection is followed. A valid document is far shallower; the
/// bound is what ends a fragment that spreads itself.
const MAX_DEPTH: usize = 64;

/// Every tracked table of a deployment, indexed the ways a walk asks for one.
pub(super) struct Tables<'a> {
    metadata: &'a Metadata,
    catalogs: &'a HashMap<String, Catalog>,
    query_roots: HashMap<String, (TableRef, Shape)>,
    mutation_roots: HashMap<String, (TableRef, Shape)>,
    /// By source and qualified name: where a relationship leads.
    by_qualified: HashMap<(usize, String, String), TableRef>,
    /// By the name an agent sees. The first table of that name wins, as it
    /// does when a tool call names a table.
    by_base: BTreeMap<String, TableRef>,
}

/// One relationship of a table: where it leads and what it joins on.
pub(super) struct Relationship<'a> {
    pub(super) name: &'a str,
    pub(super) comment: Option<&'a str>,
    /// An array relationship: many rows of the target for one of this table.
    pub(super) array: bool,
    pub(super) target: TableRef,
    /// The column pairs it joins on — this table's column, then the target's —
    /// or nothing when the database that would say was not introspected.
    pub(super) join: Option<Vec<(String, String)>>,
}

/// The key columns of an object relationship whose key is on its own table.
fn local_columns(columns: &donat_metadata::ObjRelFkColumns) -> Vec<&str> {
    match columns {
        donat_metadata::ObjRelFkColumns::Single(column) => vec![column],
        donat_metadata::ObjRelFkColumns::Multiple(columns) => {
            columns.iter().map(String::as_str).collect()
        }
        donat_metadata::ObjRelFkColumns::Remote(_) => Vec::new(),
    }
}

fn manual_join(manual: &donat_metadata::ManualConfiguration) -> Vec<(String, String)> {
    manual
        .column_mapping
        .iter()
        .map(|(here, there)| (here.clone(), there.clone()))
        .collect()
}

impl<'a> Tables<'a> {
    pub(super) fn new(metadata: &'a Metadata, catalogs: &'a HashMap<String, Catalog>) -> Self {
        let mut query_roots = HashMap::new();
        let mut mutation_roots = HashMap::new();
        let mut by_qualified = HashMap::new();
        let mut by_base = BTreeMap::new();
        for (source_index, source) in metadata.sources.iter().enumerate() {
            for (table_index, entry) in source.tables.iter().enumerate() {
                let table = TableRef {
                    source: source_index,
                    table: table_index,
                };
                by_qualified
                    .entry((
                        source_index,
                        entry.table.schema().to_string(),
                        entry.table.name().to_string(),
                    ))
                    .or_insert(table);
                let base = donat_schema::table_base_name(entry);
                by_base.entry(base.clone()).or_insert(table);

                let names = donat_schema::root_names(entry);
                for (name, shape) in [
                    (names.select, Shape::Rows),
                    (names.select_by_pk, Shape::Rows),
                    (names.select_aggregate, Shape::Aggregate),
                ] {
                    query_roots.entry(name).or_insert((table, shape));
                }

                let crud = donat_schema::crud_roots(entry);
                let custom = entry.configuration.as_ref().map(|c| &c.custom_root_fields);
                let named = |key: &str, default: String| {
                    custom.and_then(|m| m.get(key).cloned()).unwrap_or(default)
                };
                for (name, shape) in [
                    (crud.insert, Shape::MutationResponse),
                    (crud.update, Shape::MutationResponse),
                    (crud.delete, Shape::MutationResponse),
                    (
                        named("insert_one", format!("insert_{base}_one")),
                        Shape::Rows,
                    ),
                    (
                        named("update_by_pk", format!("update_{base}_by_pk")),
                        Shape::Rows,
                    ),
                    (
                        named("delete_by_pk", format!("delete_{base}_by_pk")),
                        Shape::Rows,
                    ),
                ] {
                    mutation_roots.entry(name).or_insert((table, shape));
                }
            }
        }
        Self {
            metadata,
            catalogs,
            query_roots,
            mutation_roots,
            by_qualified,
            by_base,
        }
    }

    pub(super) fn source(&self, table: TableRef) -> &'a Source {
        &self.metadata.sources[table.source]
    }

    pub(super) fn entry(&self, table: TableRef) -> &'a TableEntry {
        &self.source(table).tables[table.table]
    }

    /// The table an agent means by `base`.
    pub(super) fn by_base_name(&self, base: &str) -> Option<TableRef> {
        self.by_base.get(base).copied()
    }

    /// The table `source` tracks as `table`.
    pub(super) fn find(&self, source: &str, table: &QualifiedTable) -> Option<TableRef> {
        let source = self
            .metadata
            .sources
            .iter()
            .position(|candidate| candidate.name == source)?;
        self.by_qualified
            .get(&(source, table.schema().to_string(), table.name().to_string()))
            .copied()
    }

    /// The tracked table `mcp.yaml` names as `schema.name`, in whichever
    /// source tracks it first.
    pub(super) fn by_qualified_name(&self, qualified: &QualifiedTable) -> Option<TableRef> {
        self.metadata
            .sources
            .iter()
            .enumerate()
            .find_map(|(source, _)| {
                self.by_qualified
                    .get(&(
                        source,
                        qualified.schema().to_string(),
                        qualified.name().to_string(),
                    ))
                    .copied()
            })
    }

    /// The table's columns as the database reports them, or nothing when its
    /// source was not introspected.
    pub(super) fn catalog_columns(&self, table: TableRef) -> Option<Vec<&'a str>> {
        self.table_info(table)
            .map(|info| info.columns.iter().map(|c| c.name.as_str()).collect())
    }

    /// Where the relationship `name` of `table` leads, when it leads to a
    /// tracked table of the same source.
    fn relationship_target(&self, table: TableRef, name: &str) -> Option<TableRef> {
        let entry = self.entry(table);
        if let Some(relationship) = entry
            .object_relationships
            .iter()
            .find(|relationship| relationship.name == name)
        {
            return self.object_target(table, relationship);
        }
        let relationship = entry
            .array_relationships
            .iter()
            .find(|relationship| relationship.name == name)?;
        self.array_target(table, relationship)
    }

    /// The tracked table `target` names in the source of `table`, when that
    /// source has relationships at all.
    fn same_source(&self, table: TableRef, target: &QualifiedTable) -> Option<TableRef> {
        if !crate::mcp::source_capabilities(self.source(table).kind).relationships {
            return None;
        }
        self.by_qualified
            .get(&(
                table.source,
                target.schema().to_string(),
                target.name().to_string(),
            ))
            .copied()
    }

    /// The table as the database reports it, or nothing when its source was
    /// not introspected.
    pub(super) fn table_info(&self, table: TableRef) -> Option<&'a donat_catalog::TableInfo> {
        let entry = self.entry(table);
        self.catalogs
            .get(&self.source(table).name)?
            .table(entry.table.schema(), entry.table.name())
    }

    /// Where an object relationship of `table` leads.
    fn object_target(
        &self,
        table: TableRef,
        relationship: &donat_metadata::ObjectRelationship,
    ) -> Option<TableRef> {
        let using = &relationship.using;
        if let Some(manual) = &using.manual_configuration {
            return self.same_source(table, &manual.remote_table);
        }
        match using.foreign_key_constraint_on.as_ref()? {
            donat_metadata::ObjRelFkColumns::Remote(remote) => {
                self.same_source(table, &remote.table)
            }
            // The key is on this table, so the database says where it points.
            local => {
                let foreign_key = self.local_foreign_key(table, &local_columns(local))?;
                self.same_source(
                    table,
                    &QualifiedTable::Qualified {
                        schema: foreign_key.referenced_schema.clone(),
                        name: foreign_key.referenced_table.clone(),
                    },
                )
            }
        }
    }

    /// Where an array relationship of `table` leads.
    fn array_target(
        &self,
        table: TableRef,
        relationship: &donat_metadata::ArrayRelationship,
    ) -> Option<TableRef> {
        let using = &relationship.using;
        match (
            &using.manual_configuration,
            &using.foreign_key_constraint_on,
        ) {
            (Some(manual), _) => self.same_source(table, &manual.remote_table),
            (None, Some(foreign_key)) => self.same_source(table, &foreign_key.table),
            (None, None) => None,
        }
    }

    /// The foreign key of `table` over exactly `columns`.
    fn local_foreign_key(
        &self,
        table: TableRef,
        columns: &[&str],
    ) -> Option<&'a donat_catalog::ForeignKey> {
        self.table_info(table)?.foreign_keys.iter().find(|key| {
            key.column_mapping.len() == columns.len()
                && columns
                    .iter()
                    .all(|column| key.column_mapping.contains_key(*column))
        })
    }

    /// Every relationship of `table` that leads to a tracked table of the same
    /// source, object relationships first, each in the order the metadata
    /// declares it.
    pub(super) fn relationships(&self, table: TableRef) -> Vec<Relationship<'a>> {
        let entry = self.entry(table);
        let object = entry
            .object_relationships
            .iter()
            .filter_map(|relationship| {
                Some(Relationship {
                    name: &relationship.name,
                    comment: relationship.comment.as_deref(),
                    array: false,
                    target: self.object_target(table, relationship)?,
                    join: self.object_join(table, relationship),
                })
            });
        let array = entry.array_relationships.iter().filter_map(|relationship| {
            let target = self.array_target(table, relationship)?;
            let using = &relationship.using;
            let join = match (
                &using.manual_configuration,
                &using.foreign_key_constraint_on,
            ) {
                (Some(manual), _) => Some(manual_join(manual)),
                (None, Some(foreign_key)) => self.remote_join(table, target, foreign_key),
                (None, None) => None,
            };
            Some(Relationship {
                name: &relationship.name,
                comment: relationship.comment.as_deref(),
                array: true,
                target,
                join,
            })
        });
        object.chain(array).collect()
    }

    /// The column pairs an object relationship joins on.
    fn object_join(
        &self,
        table: TableRef,
        relationship: &donat_metadata::ObjectRelationship,
    ) -> Option<Vec<(String, String)>> {
        let using = &relationship.using;
        if let Some(manual) = &using.manual_configuration {
            return Some(manual_join(manual));
        }
        match using.foreign_key_constraint_on.as_ref()? {
            donat_metadata::ObjRelFkColumns::Remote(remote) => {
                let target = self.same_source(table, &remote.table)?;
                self.remote_join(table, target, remote)
            }
            local => {
                let columns = local_columns(local);
                let foreign_key = self.local_foreign_key(table, &columns)?;
                columns
                    .iter()
                    .map(|column| {
                        let referenced = foreign_key.column_mapping.get(*column)?;
                        Some((column.to_string(), referenced.clone()))
                    })
                    .collect()
            }
        }
    }

    /// The column pairs of a relationship whose key is on the table it leads
    /// to: this table's column first, then the key column that references it.
    fn remote_join(
        &self,
        table: TableRef,
        target: TableRef,
        constraint: &donat_metadata::ArrRelFkConstraint,
    ) -> Option<Vec<(String, String)>> {
        let columns: Vec<&str> = match (&constraint.columns, &constraint.column) {
            (Some(columns), _) => columns.iter().map(String::as_str).collect(),
            (None, Some(column)) => vec![column],
            (None, None) => return None,
        };
        let here = &self.entry(table).table;
        let foreign_key = self.local_foreign_key(target, &columns).filter(|key| {
            key.referenced_schema == here.schema() && key.referenced_table == here.name()
        })?;
        columns
            .iter()
            .map(|column| {
                let referenced = foreign_key.column_mapping.get(*column)?;
                Some((referenced.clone(), column.to_string()))
            })
            .collect()
    }

    /// The catalog column a selected field is, when it is one.
    fn column(&self, table: TableRef, field: &str) -> Option<String> {
        let entry = self.entry(table);
        let column = donat_schema::column_db_name(entry, field);
        match self.catalog_columns(table) {
            Some(columns) => columns.contains(&column.as_str()).then_some(column),
            // Without the database, anything that is not declared to be
            // something else is taken to be a column.
            None => {
                let relationship = field.strip_suffix("_aggregate").unwrap_or(field);
                let declared_otherwise = field.starts_with("__")
                    || entry.computed_fields.iter().any(|f| f.name == field)
                    || entry.remote_relationships.iter().any(|r| r.name == field)
                    || entry.object_relationships.iter().any(|r| r.name == field)
                    || entry
                        .array_relationships
                        .iter()
                        .any(|r| r.name == field || r.name == relationship);
                (!declared_otherwise).then_some(column)
            }
        }
    }
}

/// The tables `query` reaches and the catalog columns it names on each. A
/// table reached with no column named — a mutation that asks only for
/// `affected_rows` — is present with an empty set. A document that does not
/// parse reaches nothing.
pub(super) fn saved_query_reach(
    tables: &Tables<'_>,
    query: &str,
) -> BTreeMap<TableRef, BTreeSet<String>> {
    let Ok(document) = graphql_parser::parse_query::<String>(query) else {
        return BTreeMap::new();
    };
    let mut walk = Walk {
        tables,
        fragments: document
            .definitions
            .iter()
            .filter_map(|definition| match definition {
                Definition::Fragment(fragment) => Some((fragment.name.as_str(), fragment)),
                Definition::Operation(_) => None,
            })
            .collect(),
        reached: BTreeMap::new(),
    };
    for definition in &document.definitions {
        let Definition::Operation(operation) = definition else {
            continue;
        };
        let (selection, mutation) = match operation {
            OperationDefinition::SelectionSet(selection) => (selection, false),
            OperationDefinition::Query(query) => (&query.selection_set, false),
            OperationDefinition::Subscription(subscription) => (&subscription.selection_set, false),
            OperationDefinition::Mutation(mutation) => (&mutation.selection_set, true),
        };
        walk.roots(selection, mutation);
    }
    walk.reached
}

struct Walk<'t, 'd, 'q> {
    tables: &'t Tables<'t>,
    fragments: HashMap<&'d str, &'d FragmentDefinition<'q, String>>,
    reached: BTreeMap<TableRef, BTreeSet<String>>,
}

impl<'d, 'q> Walk<'_, 'd, 'q> {
    /// The fields of a selection set, with fragments spread in place.
    fn fields(
        &self,
        selection: &'d SelectionSet<'q, String>,
        depth: usize,
        out: &mut Vec<&'d Field<'q, String>>,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        for item in &selection.items {
            match item {
                Selection::Field(field) => out.push(field),
                Selection::InlineFragment(inline) => {
                    self.fields(&inline.selection_set, depth + 1, out);
                }
                Selection::FragmentSpread(spread) => {
                    if let Some(fragment) = self.fragments.get(spread.fragment_name.as_str()) {
                        self.fields(&fragment.selection_set, depth + 1, out);
                    }
                }
            }
        }
    }

    fn fields_of(
        &self,
        selection: &'d SelectionSet<'q, String>,
        depth: usize,
    ) -> Vec<&'d Field<'q, String>> {
        let mut fields = Vec::new();
        self.fields(selection, depth, &mut fields);
        fields
    }

    fn roots(&mut self, selection: &'d SelectionSet<'q, String>, mutation: bool) {
        for field in self.fields_of(selection, 0) {
            let roots = if mutation {
                &self.tables.mutation_roots
            } else {
                &self.tables.query_roots
            };
            // A root that is no table's — an action, a command, a function —
            // reaches no table this walk can name.
            let Some(&(table, shape)) = roots.get(field.name.as_str()) else {
                continue;
            };
            self.shaped(table, shape, &field.selection_set, 1);
        }
    }

    fn shaped(
        &mut self,
        table: TableRef,
        shape: Shape,
        selection: &'d SelectionSet<'q, String>,
        depth: usize,
    ) {
        self.reached.entry(table).or_default();
        if depth > MAX_DEPTH {
            return;
        }
        match shape {
            Shape::Rows => self.rows(table, selection, depth),
            Shape::Aggregate => {
                for field in self.fields_of(selection, depth) {
                    match field.name.as_str() {
                        "nodes" => self.rows(table, &field.selection_set, depth + 1),
                        // `aggregate { max { price } }`: the fields under
                        // each function are the columns it is taken over.
                        "aggregate" => {
                            for function in self.fields_of(&field.selection_set, depth + 1) {
                                for column in self.fields_of(&function.selection_set, depth + 2) {
                                    self.column(table, &column.name);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Shape::MutationResponse => {
                for field in self.fields_of(selection, depth) {
                    if field.name == "returning" {
                        self.rows(table, &field.selection_set, depth + 1);
                    }
                }
            }
        }
    }

    fn rows(&mut self, table: TableRef, selection: &'d SelectionSet<'q, String>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for field in self.fields_of(selection, depth) {
            let name = field.name.as_str();
            if let Some(target) = self.tables.relationship_target(table, name) {
                self.shaped(target, Shape::Rows, &field.selection_set, depth + 1);
            } else if let Some(target) = name
                .strip_suffix("_aggregate")
                .and_then(|relationship| self.tables.relationship_target(table, relationship))
            {
                self.shaped(target, Shape::Aggregate, &field.selection_set, depth + 1);
            } else {
                self.column(table, name);
            }
        }
    }

    fn column(&mut self, table: TableRef, field: &str) {
        if let Some(column) = self.tables.column(table, field) {
            self.reached.entry(table).or_default().insert(column);
        }
    }
}
