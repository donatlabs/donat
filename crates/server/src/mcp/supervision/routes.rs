//! The `donat validate` advisory spec 014 §19 Q9 settled on: a supervised
//! write that the same person can also make another way.
//!
//! An approval supervises one published tool; it is not a permission. A role
//! the supervised tool is published to that can make the same write through
//! another published tool with no `approval:`, through GraphQL, or through a
//! RESTified endpoint has a way round the approval, and the declaration
//! supervises nothing for it. That is not an error — a deployment may serve
//! GraphQL to its own screens on purpose, and an operator's REST endpoint may
//! be meant — so `validate` warns and passes.
//!
//! "The same write" is the same command, or the same table operation: an
//! insert into the table, a delete from it, or an update that may set a
//! column the supervised call sets. A role "can make" it when its own
//! permissions admit it: the command's `permissions:`, or the role's
//! insert, update (with the column) or delete permission on the table. A
//! command-only permission is not reachable by a generic write, which is why
//! it is the honest way to declare a supervised table write. Only the surfaces
//! the deployment serves count: GraphQL and REST as
//! `DONAT_GRAPHQL_ENABLED_APIS` says, and never for a role `mcp.yaml`
//! `mcp_only_roles` serves through MCP only; MCP tools always.
//!
//! What it does not see: a command's own steps are not followed, so another
//! command that writes the same column is not named; nor is an edit of a
//! column the supervised command's guard compares with (re-price, sell,
//! re-price back). Those stay the reviewer's, and the skills say so.

use std::collections::BTreeSet;

use donat_metadata::supervision::supervised_tools;
use donat_metadata::{Columns, McpTableOperationKind, Metadata, TableEntry, role_admitted};
use graphql_parser::query::{Definition, OperationDefinition, Selection, Value as GraphqlValue};

/// One write a call makes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Write {
    Command(String),
    Insert(String),
    /// The table, and the columns the call may set; `None` for any column.
    Update(String, Option<BTreeSet<String>>),
    Delete(String),
}

/// The table entry tracking the table named `name` (the catalog name, as
/// [`Write`] holds it).
fn entry<'a>(metadata: &'a Metadata, name: &str) -> Option<&'a TableEntry> {
    metadata
        .sources
        .iter()
        .flat_map(|source| &source.tables)
        .find(|entry| entry.table.name() == name)
}

/// The columns of `entry` a list of permission entries grants `role`; `None`
/// for every column; empty when it grants none.
fn granted_columns(
    metadata: &Metadata,
    permissions: &[donat_metadata::PermissionEntry<donat_metadata::UpdatePermission>],
    role: &str,
) -> Option<BTreeSet<String>> {
    let mut columns = BTreeSet::new();
    for permission in permissions.iter().filter(|entry| {
        role_admitted(
            std::slice::from_ref(&entry.role),
            &metadata.inherited_roles,
            role,
        )
    }) {
        match &permission.permission.columns {
            Columns::Star => return None,
            Columns::List(list) => columns.extend(list.iter().cloned()),
        }
    }
    Some(columns)
}

fn holds<T>(metadata: &Metadata, list: &[donat_metadata::PermissionEntry<T>], role: &str) -> bool {
    list.iter().any(|entry| {
        role_admitted(
            std::slice::from_ref(&entry.role),
            &metadata.inherited_roles,
            role,
        )
    })
}

/// What of `write` the role `role` may make through a generic write — the
/// GraphQL or REST mutation of a table, or a command — or nothing.
fn reachable(metadata: &Metadata, write: &Write, role: &str) -> Option<Write> {
    match write {
        Write::Command(name) => metadata
            .commands
            .iter()
            .find(|command| command.name == *name)
            .filter(|command| {
                let roles: Vec<String> = command
                    .permissions
                    .iter()
                    .map(|permission| permission.role.clone())
                    .collect();
                role_admitted(&roles, &metadata.inherited_roles, role)
            })
            .map(|_| write.clone()),
        Write::Insert(table) => entry(metadata, table)
            .filter(|entry| holds(metadata, &entry.insert_permissions, role))
            .map(|_| write.clone()),
        Write::Delete(table) => entry(metadata, table)
            .filter(|entry| holds(metadata, &entry.delete_permissions, role))
            .map(|_| write.clone()),
        Write::Update(table, columns) => {
            let entry = entry(metadata, table)?;
            if !holds(metadata, &entry.update_permissions, role) {
                return None;
            }
            let granted = granted_columns(metadata, &entry.update_permissions, role);
            let both = match (columns.clone(), granted) {
                (None, None) => None,
                (Some(set), None) | (None, Some(set)) => Some(set),
                (Some(set), Some(granted)) => Some(set.intersection(&granted).cloned().collect()),
            };
            match both {
                Some(both) if both.is_empty() => None,
                both => Some(Write::Update(table.clone(), both)),
            }
        }
    }
}

/// What two writes have in common, or nothing.
fn overlap(supervised: &Write, other: &Write) -> Option<Write> {
    match (supervised, other) {
        (Write::Command(left), Write::Command(right)) if left == right => Some(supervised.clone()),
        (Write::Insert(left), Write::Insert(right)) if left == right => Some(supervised.clone()),
        (Write::Delete(left), Write::Delete(right)) if left == right => Some(supervised.clone()),
        (Write::Update(left, mine), Write::Update(right, theirs)) if left == right => {
            let both = match (mine, theirs) {
                (None, None) => None,
                (Some(set), None) | (None, Some(set)) => Some(set.clone()),
                (Some(mine), Some(theirs)) => Some(mine.intersection(theirs).cloned().collect()),
            };
            match both {
                Some(both) if both.is_empty() => None,
                both => Some(Write::Update(left.clone(), both)),
            }
        }
        _ => None,
    }
}

/// The write as the warning says it.
fn described(write: &Write) -> String {
    match write {
        Write::Command(name) => format!("command `{name}`"),
        Write::Insert(table) => format!("insert into `{table}`"),
        Write::Delete(table) => format!("delete from `{table}`"),
        Write::Update(table, None) => format!("update of `{table}`"),
        Write::Update(table, Some(columns)) => format!(
            "update of `{table}` ({})",
            columns.iter().cloned().collect::<Vec<_>>().join(", ")
        ),
    }
}

/// The operations of a table root a saved document may name, by field name.
fn table_root<'a>(metadata: &'a Metadata, field: &str) -> Option<(&'a TableEntry, &'static str)> {
    metadata
        .sources
        .iter()
        .flat_map(|source| &source.tables)
        .find_map(|entry| {
            let roots = donat_schema::crud_roots(entry);
            let custom = |key: &str, default: String| {
                entry
                    .configuration
                    .as_ref()
                    .and_then(|configuration| configuration.custom_root_fields.get(key).cloned())
                    .unwrap_or(default)
            };
            let kinds = [
                (
                    custom("insert_one", format!("{}_one", roots.insert)),
                    "insert",
                ),
                (
                    custom("update_by_pk", format!("{}_by_pk", roots.update)),
                    "update",
                ),
                (
                    custom("update_many", format!("{}_many", roots.update)),
                    "update",
                ),
                (
                    custom("delete_by_pk", format!("{}_by_pk", roots.delete)),
                    "delete",
                ),
                (roots.insert.clone(), "insert"),
                (roots.update.clone(), "update"),
                (roots.delete.clone(), "delete"),
            ];
            kinds
                .into_iter()
                .find(|(root, _)| root == field)
                .map(|(_, kind)| (entry, kind))
        })
}

/// The update operators whose object's keys are the columns an update sets.
const UPDATE_OPERATORS: [&str; 7] = [
    "_set",
    "_inc",
    "_append",
    "_prepend",
    "_delete_key",
    "_delete_elem",
    "_delete_at_path",
];

/// The columns an update's arguments set, as database names; `None` when a
/// set is a variable whose keys the document does not say.
fn set_columns(
    entry: &TableEntry,
    arguments: &[(String, GraphqlValue<'_, String>)],
) -> Option<BTreeSet<String>> {
    fn collect(
        entry: &TableEntry,
        name: &str,
        value: &GraphqlValue<'_, String>,
        columns: &mut BTreeSet<String>,
    ) -> bool {
        match (name, value) {
            (operator, GraphqlValue::Object(fields)) if UPDATE_OPERATORS.contains(&operator) => {
                columns.extend(
                    fields
                        .keys()
                        .map(|key| donat_schema::column_db_name(entry, key)),
                );
                true
            }
            (operator, _) if UPDATE_OPERATORS.contains(&operator) => false,
            ("updates", GraphqlValue::List(items)) => items.iter().all(|item| match item {
                GraphqlValue::Object(fields) => fields
                    .iter()
                    .all(|(key, value)| collect(entry, key, value, columns)),
                _ => false,
            }),
            ("updates", _) => false,
            _ => true,
        }
    }
    let mut columns = BTreeSet::new();
    arguments
        .iter()
        .all(|(name, value)| collect(entry, name, value, &mut columns))
        .then_some(columns)
}

/// The writes a saved document makes, read from its mutation's root fields.
fn document_writes(metadata: &Metadata, query: &str) -> Vec<Write> {
    let Ok(document) = graphql_parser::parse_query::<String>(query) else {
        return Vec::new();
    };
    let mut writes = Vec::new();
    for definition in &document.definitions {
        let Definition::Operation(OperationDefinition::Mutation(mutation)) = definition else {
            continue;
        };
        for item in &mutation.selection_set.items {
            let Selection::Field(field) = item else {
                continue;
            };
            if metadata
                .commands
                .iter()
                .any(|command| command.name == field.name)
            {
                writes.push(Write::Command(field.name.clone()));
                continue;
            }
            let Some((entry, kind)) = table_root(metadata, &field.name) else {
                continue;
            };
            let table = entry.table.name().to_string();
            writes.push(match kind {
                "insert" => Write::Insert(table),
                "delete" => Write::Delete(table),
                _ => Write::Update(table, set_columns(entry, &field.arguments)),
            });
        }
    }
    writes
}

/// The writes a call of the published tool `name` by `role` makes.
fn tool_writes(metadata: &Metadata, name: &str, role: &str) -> Vec<Write> {
    if let Some(saved) = metadata.mcp.tools.iter().find(|tool| tool.name == name) {
        return saved
            .source
            .saved_query
            .as_ref()
            .and_then(|source| crate::mcp::saved_query_text(metadata, source))
            .map(|query| document_writes(metadata, query))
            .unwrap_or_default();
    }
    let Some((table, kind)) = metadata.mcp.table_tools.iter().find_map(|entry| {
        entry
            .operations
            .iter()
            .find(|operation| operation.name == name)
            .map(|operation| (entry.table.name().to_string(), operation.operation))
    }) else {
        return Vec::new();
    };
    match kind {
        McpTableOperationKind::Query => Vec::new(),
        McpTableOperationKind::Insert => vec![Write::Insert(table)],
        McpTableOperationKind::Delete => vec![Write::Delete(table)],
        McpTableOperationKind::Update => {
            let columns = entry(metadata, &table)
                .and_then(|entry| granted_columns(metadata, &entry.update_permissions, role));
            vec![Write::Update(table, columns)]
        }
    }
}

/// Every published tool with no `approval:`, as `(name, permissions)`.
fn unsupervised_tools(metadata: &Metadata) -> Vec<(&str, &[String])> {
    let saved = metadata
        .mcp
        .tools
        .iter()
        .filter(|tool| tool.approval.is_none())
        .map(|tool| (tool.name.as_str(), tool.permissions.as_slice()));
    let table = metadata
        .mcp
        .table_tools
        .iter()
        .flat_map(|entry| &entry.operations)
        .filter(|operation| operation.approval.is_none())
        .map(|operation| (operation.name.as_str(), operation.permissions.as_slice()));
    saved.chain(table).collect()
}

/// Every warning for a supervised write some requester can make another way,
/// with the surfaces the deployment serves: GraphQL and REST as told, MCP
/// always. Each is one line, ready to print.
pub fn second_routes(metadata: &Metadata, graphql: bool, rest: bool) -> Vec<String> {
    let mut warnings = Vec::new();
    let roles = donat_metadata::declared_roles(metadata);
    for (tool, permissions, _) in supervised_tools(&metadata.mcp) {
        for role in roles
            .iter()
            .filter(|role| role_admitted(permissions, &metadata.inherited_roles, role))
        {
            let mut routes: Vec<(String, Write)> = Vec::new();
            for write in tool_writes(metadata, tool, role) {
                for (other, other_permissions) in unsupervised_tools(metadata) {
                    if other == tool
                        || !role_admitted(other_permissions, &metadata.inherited_roles, role)
                    {
                        continue;
                    }
                    for theirs in tool_writes(metadata, other, role) {
                        if let Some(both) = overlap(&write, &theirs)
                            .and_then(|both| reachable(metadata, &both, role))
                        {
                            routes.push((format!("tool `{other}`"), both));
                        }
                    }
                }
                // A role `mcp_only_roles` names has no GraphQL or REST to go
                // round the approval by: those surfaces refuse its sessions.
                let off_mcp = !metadata.is_mcp_only_role(role);
                if graphql
                    && off_mcp
                    && let Some(both) = reachable(metadata, &write, role)
                {
                    routes.push(("GraphQL".to_string(), both));
                }
                if rest && off_mcp {
                    for endpoint in &metadata.rest_endpoints {
                        let query = metadata
                            .query_collections
                            .iter()
                            .filter(|collection| {
                                collection.name == endpoint.definition.query.collection_name
                            })
                            .flat_map(|collection| &collection.definition.queries)
                            .find(|query| query.name == endpoint.definition.query.query_name);
                        let Some(query) = query else {
                            continue;
                        };
                        for theirs in document_writes(metadata, &query.query) {
                            if let Some(both) = overlap(&write, &theirs)
                                .and_then(|both| reachable(metadata, &both, role))
                            {
                                routes.push((format!("REST endpoint `{}`", endpoint.name), both));
                            }
                        }
                    }
                }
            }
            for (route, write) in routes {
                let warning = format!(
                    "warning: $.mcp.approval: tool `{tool}` waits for approval, and role `{role}` can make the same write without it through {route}: {}",
                    described(&write)
                );
                if !warnings.contains(&warning) {
                    warnings.push(warning);
                }
            }
        }
    }
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_writes_overlap_on_the_same_operation_of_the_same_table_only() {
        let columns = |names: &[&str]| Some(names.iter().map(|name| name.to_string()).collect());
        let update = |names: &[&str]| Write::Update("pet".to_string(), columns(names));
        assert_eq!(
            overlap(&update(&["price", "status"]), &update(&["price", "name"])),
            Some(update(&["price"]))
        );
        assert_eq!(overlap(&update(&["status"]), &update(&["name"])), None);
        assert_eq!(
            overlap(
                &update(&["status"]),
                &Write::Update("pet".to_string(), None)
            ),
            Some(update(&["status"]))
        );
        assert_eq!(
            overlap(&Write::Insert("pet".to_string()), &update(&["status"])),
            None
        );
        assert_eq!(
            overlap(
                &Write::Command("sell".to_string()),
                &Write::Command("sell".to_string())
            ),
            Some(Write::Command("sell".to_string()))
        );
        assert_eq!(
            overlap(
                &Write::Delete("pet".to_string()),
                &Write::Delete("order".to_string())
            ),
            None
        );
        assert_eq!(
            described(&update(&["status", "price"])),
            "update of `pet` (price, status)"
        );
        assert_eq!(
            described(&Write::Command("mark_pet_sold".to_string())),
            "command `mark_pet_sold`"
        );
    }
}
