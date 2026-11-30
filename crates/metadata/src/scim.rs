//! `scim.yaml`: an identity provider provisions people (ADR
//! api-surfaces/032).
//!
//! The file names the one role the `/scim/v2` routes answer, and the role a
//! person the provider creates is given. Everything else — which columns the
//! provider reads and writes, which rows it reaches, its tenant — is that
//! role's ordinary permissions on the tracked `donat.auth_user`: SCIM is a
//! translation into GraphQL over that table, never a second authority.

use serde::{Deserialize, Serialize};

use crate::types::{Columns, Metadata, TableEntry};

/// The engine's table of people.
pub const USERS_SCHEMA: &str = "donat";
pub const USERS_TABLE: &str = "auth_user";

/// The columns every SCIM answer reads: what a User is made of.
pub const READ_COLUMNS: [&str; 7] = [
    "user_id",
    "user_email",
    "user_alias",
    "user_role",
    "blocked",
    "created_at",
    "updated_at",
];

/// The SCIM declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScimMetadata {
    /// The only role the routes answer: the role of the provider's access key.
    pub role: String,
    /// The role a person the provider creates is given. Absent, the row is
    /// created with none, and the first single sign-on decides it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_role: Option<String>,
}

/// The tracked `donat.auth_user`, when the deployment tracks it.
pub fn users_table(metadata: &Metadata) -> Option<(&str, &TableEntry)> {
    metadata.sources.iter().find_map(|source| {
        source
            .tables
            .iter()
            .find(|entry| entry.table.schema() == USERS_SCHEMA && entry.table.name() == USERS_TABLE)
            .map(|entry| (source.name.as_str(), entry))
    })
}

fn admits(columns: &Columns, column: &str) -> bool {
    match columns {
        Columns::Star => true,
        Columns::List(list) => list.iter().any(|name| name == column),
    }
}

/// Why `scim.yaml` cannot be served, each as a sentence; empty when it can.
///
/// Only what the metadata alone can say. What a permission's filter or
/// preset does is the deployment's to decide, and is applied, like any
/// permission, when a request runs.
pub fn problems(metadata: &Metadata) -> Vec<String> {
    let Some(scim) = &metadata.scim else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    let declared = crate::roles::declared_roles(metadata);
    if scim.role.trim().is_empty() {
        problems.push("scim.role must name a role".to_string());
        return problems;
    }
    if scim.default_role.as_deref() == Some(scim.role.as_str()) {
        problems.push(format!(
            "scim.default_role is scim.role `{}`: every person the provider creates could provision people",
            scim.role
        ));
    }
    if let Some(default_role) = &scim.default_role
        && !declared.contains(default_role)
    {
        problems.push(format!(
            "scim.default_role `{default_role}` is not a role this deployment declares: a person created with it could do nothing"
        ));
    }
    let Some((_, users)) = users_table(metadata) else {
        problems.push(format!(
            "scim.yaml needs {USERS_SCHEMA}.{USERS_TABLE} tracked, with permissions for `{}`: SCIM reads and writes people through that table",
            scim.role
        ));
        return problems;
    };
    // The planner's rule for which select permissions a role holds: its own
    // entry, or for an inherited role the entries of the roles it is built of.
    let selects = crate::roles::select_permissions(
        &metadata.inherited_roles,
        &users.select_permissions,
        &scim.role,
    );
    if selects.is_empty() {
        problems.push(format!(
            "scim.role `{}` has no select permission on {USERS_SCHEMA}.{USERS_TABLE}: SCIM answers every request with the person it is about",
            scim.role
        ));
        return problems;
    }
    let missing: Vec<&str> = READ_COLUMNS
        .iter()
        .copied()
        .filter(|column| !selects.iter().any(|select| admits(&select.columns, column)))
        .collect();
    if !missing.is_empty() {
        problems.push(format!(
            "scim.role `{}` cannot select {} on {USERS_SCHEMA}.{USERS_TABLE}: a SCIM User is made of {}",
            scim.role,
            missing.join(", "),
            READ_COLUMNS.join(", ")
        ));
    }
    if !selects.iter().any(|select| select.allow_aggregations) {
        problems.push(format!(
            "scim.role `{}` needs allow_aggregations on {USERS_SCHEMA}.{USERS_TABLE}: every SCIM list says how many people it has in all",
            scim.role
        ));
    }
    if let Some(default_role) = &scim.default_role {
        let sets_role = users
            .insert_permissions
            .iter()
            .find(|entry| entry.role == scim.role)
            .is_some_and(|insert| admits(&insert.permission.columns, "user_role"));
        if !sets_role {
            problems.push(format!(
                "scim.default_role `{default_role}` is given on insert, and scim.role `{}` cannot insert user_role on {USERS_SCHEMA}.{USERS_TABLE}",
                scim.role
            ));
        }
    }
    problems
}

/// Why the deployment may not start with `unauthorized_role` as the role its
/// unauthenticated requests run as: it would be the provider's.
pub fn unauthorized_problem(
    metadata: &Metadata,
    unauthorized_role: Option<&str>,
) -> Option<String> {
    let scim = metadata.scim.as_ref()?;
    (unauthorized_role == Some(scim.role.as_str())).then(|| {
        format!(
            "scim.role `{}` is DONAT_GRAPHQL_UNAUTHORIZED_ROLE: anybody could provision people. Name a role only the provider's access key is issued for",
            scim.role
        )
    })
}
