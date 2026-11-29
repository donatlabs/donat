//! Which roles a deployment declares, and which of them a role list admits.
//!
//! A role is not declared anywhere on its own: it exists because something
//! grants it a permission, or because `inherited_roles` composes it out of
//! others. A declaration that names a role nothing grants anything to — a
//! misspelling, most often — would otherwise load and then be served to
//! nobody.

use std::collections::{BTreeSet, HashSet};

use crate::types::{InheritedRole, Metadata, PermissionEntry, SelectPermission, Source};

/// Every role that holds a permission anywhere in the deployment: a table
/// permission of any kind in any source, a command permission, an action
/// permission or a remote-schema permission — and every name
/// `inherited_roles` declares.
pub fn declared_roles(metadata: &Metadata) -> BTreeSet<String> {
    let mut roles = BTreeSet::new();
    for source in &metadata.sources {
        table_roles(source, &mut roles);
    }
    for command in &metadata.commands {
        roles.extend(command.permissions.iter().map(|p| p.role.clone()));
    }
    for action in &metadata.actions {
        roles.extend(action.permissions.iter().map(|p| p.role.clone()));
    }
    for remote_schema in &metadata.remote_schemas {
        roles.extend(remote_schema.permissions.iter().map(|p| p.role.clone()));
    }
    roles.extend(metadata.inherited_roles.iter().map(|r| r.role_name.clone()));
    roles
}

/// The roles that hold a table or command permission in one source. Actions,
/// remote schemas and inherited roles belong to no source and are not here.
pub(crate) fn declared_roles_in_source(metadata: &Metadata, source_name: &str) -> BTreeSet<String> {
    let mut roles = BTreeSet::new();
    for source in metadata.sources.iter().filter(|s| s.name == source_name) {
        table_roles(source, &mut roles);
    }
    for command in metadata.commands.iter().filter(|c| c.source == source_name) {
        roles.extend(command.permissions.iter().map(|p| p.role.clone()));
    }
    roles
}

fn table_roles(source: &Source, roles: &mut BTreeSet<String>) {
    for entry in &source.tables {
        for role in entry
            .select_permissions
            .iter()
            .map(|p| &p.role)
            .chain(entry.insert_permissions.iter().map(|p| &p.role))
            .chain(entry.update_permissions.iter().map(|p| &p.role))
            .chain(entry.delete_permissions.iter().map(|p| &p.role))
            .chain(entry.command_select_permissions.iter().map(|p| &p.role))
            .chain(entry.command_insert_permissions.iter().map(|p| &p.role))
            .chain(entry.command_update_permissions.iter().map(|p| &p.role))
            .chain(entry.command_delete_permissions.iter().map(|p| &p.role))
        {
            roles.insert(role.clone());
        }
    }
}

/// Whether a role list — `permissions` on a published tool, `context.permissions`,
/// `roles` in a knowledge file — admits `role`.
///
/// It does when it lists the role itself, or when the role is an inherited one
/// and the list names one of the roles it is composed of. This is the rule a
/// published tool's `permissions` are read by when a call arrives.
pub fn role_admitted(
    permissions: &[String],
    inherited_roles: &[InheritedRole],
    role: &str,
) -> bool {
    if permissions.iter().any(|allowed| allowed == role) {
        return true;
    }
    let parents = base_roles(inherited_roles, role);
    permissions
        .iter()
        .any(|allowed| parents.iter().any(|parent| parent == allowed))
}

/// The select permissions a role holds through one table's list: its own
/// entry, or for an inherited role with none of its own, the entries of the
/// roles it is composed of. Empty when the role may not select the table.
///
/// This is the planner's rule for a role's view of a table — a direct
/// permission overrides the inherited combination — stated over metadata, so
/// that a load-time check and a request agree on which permissions apply.
pub fn select_permissions<'a>(
    inherited_roles: &[InheritedRole],
    list: &'a [PermissionEntry<SelectPermission>],
    role: &str,
) -> Vec<&'a SelectPermission> {
    fn visit<'a>(
        inherited_roles: &[InheritedRole],
        list: &'a [PermissionEntry<SelectPermission>],
        role: &str,
        visiting: &mut HashSet<String>,
    ) -> Vec<&'a SelectPermission> {
        if let Some(entry) = list.iter().find(|entry| entry.role == role) {
            return vec![&entry.permission];
        }
        if !visiting.insert(role.to_string()) {
            return Vec::new();
        }
        let mut permissions = Vec::new();
        if let Some(inherited) = inherited_roles.iter().find(|r| r.role_name == role) {
            for parent in &inherited.role_set {
                permissions.extend(visit(inherited_roles, list, parent, visiting));
            }
        }
        visiting.remove(role);
        permissions
    }

    visit(inherited_roles, list, role, &mut HashSet::new())
}

/// The roles an inherited role is composed of, followed down to roles that are
/// not themselves inherited. Empty for a role that is not inherited.
fn base_roles(inherited_roles: &[InheritedRole], role: &str) -> Vec<String> {
    fn visit(
        inherited_roles: &[InheritedRole],
        original: &str,
        current: &str,
        seen: &mut HashSet<String>,
        out: &mut Vec<String>,
    ) {
        if !seen.insert(current.to_string()) {
            return;
        }
        match inherited_roles.iter().find(|r| r.role_name == current) {
            Some(inherited) => {
                for parent in &inherited.role_set {
                    visit(inherited_roles, original, parent, seen, out);
                }
            }
            None if current != original => out.push(current.to_string()),
            None => {}
        }
    }

    let mut out = Vec::new();
    visit(inherited_roles, role, role, &mut HashSet::new(), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn metadata(value: serde_json::Value) -> Metadata {
        serde_json::from_value(value).expect("metadata deserializes")
    }

    fn names(roles: &BTreeSet<String>) -> Vec<&str> {
        roles.iter().map(String::as_str).collect()
    }

    #[test]
    fn declared_roles_cover_every_place_a_role_holds_a_permission() {
        let metadata = metadata(json!({
            "version": 3,
            "sources": [
                {
                    "name": "default",
                    "kind": "postgres",
                    "configuration": {},
                    "tables": [{
                        "table": { "schema": "public", "name": "pet" },
                        "select_permissions": [
                            { "role": "reader", "permission": { "columns": "*", "filter": {} } }
                        ],
                        "insert_permissions": [
                            { "role": "writer", "permission": { "columns": "*", "check": {} } }
                        ],
                        "update_permissions": [
                            { "role": "editor", "permission": { "columns": "*", "filter": {} } }
                        ],
                        "delete_permissions": [
                            { "role": "remover", "permission": { "filter": {} } }
                        ],
                        "command_select_permissions": [
                            { "role": "worker", "permission": { "columns": "*", "filter": {} } }
                        ]
                    }]
                },
                {
                    "name": "archive",
                    "kind": "postgres",
                    "configuration": {},
                    "tables": [{
                        "table": { "schema": "public", "name": "old_pet" },
                        "select_permissions": [
                            { "role": "archivist", "permission": { "columns": "*", "filter": {} } }
                        ]
                    }]
                }
            ],
            "actions": [{
                "name": "ping",
                "definition": { "handler": "http://127.0.0.1:1/ping" },
                "permissions": [{ "role": "caller" }]
            }],
            "remote_schemas": [{
                "name": "weather",
                "definition": { "url": "http://127.0.0.1:1/graphql" },
                "permissions": [
                    { "role": "forecaster", "definition": { "schema": "type Query { ok: Boolean }" } }
                ]
            }],
            "inherited_roles": [
                { "role_name": "manager", "role_set": ["reader", "writer"] }
            ]
        }));

        assert_eq!(
            names(&declared_roles(&metadata)),
            [
                "archivist",
                "caller",
                "editor",
                "forecaster",
                "manager",
                "reader",
                "remover",
                "worker",
                "writer"
            ]
        );
        // One source's roles are the ones its own tables and commands name.
        assert_eq!(
            names(&declared_roles_in_source(&metadata, "archive")),
            ["archivist"]
        );
        assert_eq!(
            names(&declared_roles_in_source(&metadata, "default")),
            ["editor", "reader", "remover", "worker", "writer"]
        );
    }

    #[test]
    fn a_role_list_admits_a_listed_role_and_an_inherited_role_built_on_one() {
        let inherited = vec![
            InheritedRole {
                role_name: "manager".to_string(),
                role_set: vec!["staff".to_string(), "auditor".to_string()],
            },
            InheritedRole {
                role_name: "director".to_string(),
                role_set: vec!["manager".to_string()],
            },
            // A cycle is not a deployment anybody means, and must still end.
            InheritedRole {
                role_name: "loop_a".to_string(),
                role_set: vec!["loop_b".to_string()],
            },
            InheritedRole {
                role_name: "loop_b".to_string(),
                role_set: vec!["loop_a".to_string()],
            },
        ];
        let staff = vec!["staff".to_string()];

        assert!(role_admitted(&staff, &inherited, "staff"));
        assert!(role_admitted(&staff, &inherited, "manager"));
        assert!(role_admitted(&staff, &inherited, "director"));
        assert!(!role_admitted(&staff, &inherited, "auditor"));
        assert!(!role_admitted(&staff, &inherited, "customer"));
        assert!(!role_admitted(&staff, &inherited, "loop_a"));
        // Listing an inherited role admits that role, not the roles under it.
        let manager = vec!["manager".to_string()];
        assert!(role_admitted(&manager, &inherited, "manager"));
        assert!(!role_admitted(&manager, &inherited, "staff"));
        // Nor a role composed of it: inheritance is followed down to the roles
        // that are not inherited, and only those are looked up in the list.
        assert!(!role_admitted(&manager, &inherited, "director"));
        assert!(!role_admitted(&[], &inherited, "staff"));
    }
}
