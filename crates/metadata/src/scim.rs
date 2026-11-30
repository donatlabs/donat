//! `scim.yaml`: an identity provider provisions people (ADR
//! api-surfaces/032).
//!
//! The file names the one role the `/scim/v2` routes answer, and the role a
//! person the provider creates is given. Everything else — which columns the
//! provider reads and writes, which rows it reaches, its tenant — is that
//! role's ordinary permissions on the tracked `donat.auth_user`: SCIM is a
//! translation into GraphQL over that table, never a second authority.
//!
//! `groups:` maps the directory's groups onto declared roles (ADR
//! api-surfaces/035). A person has one role, so a person is in at most one
//! declared group: joining one sets `user_role` to its role, leaving it sets
//! `default_role`. Both are updates under the provider's update permission,
//! and a group whose role that permission could not set is refused here.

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
    /// The directory's groups the provider may put people in, each the
    /// display name the provider shows and the declared role it means.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<ScimGroup>,
}

/// One declared group: what the provider calls it, and the role a member has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScimGroup {
    /// The display name the provider shows (`displayName`).
    pub name: String,
    /// The role a member of the group is given. The group's SCIM `id` is
    /// this name: stable as long as the declaration is.
    pub role: String,
}

impl ScimMetadata {
    /// The group whose role is `role`, if one is declared.
    pub fn group_of_role(&self, role: &str) -> Option<&ScimGroup> {
        self.groups.iter().find(|group| group.role == role)
    }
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
    problems.extend(group_problems(metadata, scim, users));
    problems
}

/// What a static reading of a permission expression says, for a row of
/// which only `user_role` is known: SQL's three values, and "cannot tell"
/// for anything that depends on another column, a session variable or a
/// relationship. Only a definite `No` or `Null` refuses a declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Truth {
    Yes,
    No,
    Null,
    Unknown,
}

impl Truth {
    fn not(self) -> Self {
        match self {
            Truth::Yes => Truth::No,
            Truth::No => Truth::Yes,
            other => other,
        }
    }

    fn and(items: impl IntoIterator<Item = Truth>) -> Self {
        let items: Vec<Truth> = items.into_iter().collect();
        if items.contains(&Truth::No) {
            Truth::No
        } else if items.contains(&Truth::Unknown) {
            Truth::Unknown
        } else if items.contains(&Truth::Null) {
            Truth::Null
        } else {
            Truth::Yes
        }
    }

    fn or(items: impl IntoIterator<Item = Truth>) -> Self {
        let items: Vec<Truth> = items.into_iter().collect();
        if items.contains(&Truth::Yes) {
            Truth::Yes
        } else if items.contains(&Truth::Unknown) || items.is_empty() {
            Truth::Unknown
        } else if items.contains(&Truth::Null) {
            Truth::Null
        } else {
            Truth::No
        }
    }

    /// A row with this reading is certainly refused.
    fn refuses(self) -> bool {
        matches!(self, Truth::No | Truth::Null)
    }
}

/// A literal role name, not a session variable.
fn literal(value: &serde_json::Value) -> Option<&str> {
    value.as_str().filter(|text| {
        let lower = text.to_ascii_lowercase();
        !lower.starts_with("x-donat-") && !lower.starts_with("x-hasura-")
    })
}

/// `expression` for a row whose `user_role` is `role` (`None`: null).
fn reading(expression: &serde_json::Value, role: Option<&str>) -> Truth {
    let Some(object) = expression.as_object() else {
        return Truth::Unknown;
    };
    Truth::and(object.iter().map(|(key, value)| match key.as_str() {
        "_and" => match value.as_array() {
            Some(items) => Truth::and(items.iter().map(|item| reading(item, role))),
            None => reading(value, role),
        },
        "_or" => match value.as_array() {
            Some(items) => Truth::or(items.iter().map(|item| reading(item, role))),
            None => reading(value, role),
        },
        "_not" => reading(value, role).not(),
        "user_role" => comparison(value, role),
        _ => Truth::Unknown,
    }))
}

/// `{ _eq: …, _in: […], … }` on `user_role`.
fn comparison(operators: &serde_json::Value, role: Option<&str>) -> Truth {
    let Some(operators) = operators.as_object() else {
        return Truth::Unknown;
    };
    Truth::and(operators.iter().map(|(operator, operand)| {
        let list = || -> Option<Vec<&str>> {
            operand
                .as_array()?
                .iter()
                .map(literal)
                .collect::<Option<Vec<&str>>>()
        };
        match (operator.as_str(), role) {
            ("_is_null", _) => match operand.as_bool() {
                Some(null) if null == role.is_none() => Truth::Yes,
                Some(_) => Truth::No,
                None => Truth::Unknown,
            },
            ("_eq" | "_neq", None) => match literal(operand) {
                Some(_) => Truth::Null,
                None => Truth::Unknown,
            },
            ("_in" | "_nin", None) => match list() {
                Some(_) => Truth::Null,
                None => Truth::Unknown,
            },
            ("_eq", Some(role)) => match literal(operand) {
                Some(value) if value == role => Truth::Yes,
                Some(_) => Truth::No,
                None => Truth::Unknown,
            },
            ("_neq", Some(role)) => match literal(operand) {
                Some(value) if value == role => Truth::No,
                Some(_) => Truth::Yes,
                None => Truth::Unknown,
            },
            ("_in", Some(role)) => match list() {
                Some(values) if values.contains(&role) => Truth::Yes,
                Some(_) => Truth::No,
                None => Truth::Unknown,
            },
            ("_nin", Some(role)) => match list() {
                Some(values) if values.contains(&role) => Truth::No,
                Some(_) => Truth::Yes,
                None => Truth::Unknown,
            },
            _ => Truth::Unknown,
        }
    }))
}

/// Why the provider's update permission could not write `user_role` as
/// `role` (`None`: cleared) on a person it manages, if it could not.
fn cannot_set(update: &crate::types::UpdatePermission, role: Option<&str>) -> Option<String> {
    let shown = role.map_or("null".to_string(), |role| format!("`{role}`"));
    if let Some(preset) = update.set.get("user_role") {
        let same = match (preset, role) {
            (serde_json::Value::Null, None) => true,
            (preset, Some(role)) => literal(preset) == Some(role),
            _ => false,
        };
        return (!same).then(|| format!("its preset sets user_role to {preset}, never {shown}"));
    }
    if !admits(&update.columns, "user_role") {
        return Some("it cannot update user_role".to_string());
    }
    if let Some(check) = &update.check
        && reading(check, role).refuses()
    {
        return Some(format!("its check refuses user_role {shown}"));
    }
    None
}

/// Why `groups:` cannot be served, each as a sentence.
fn group_problems(metadata: &Metadata, scim: &ScimMetadata, users: &TableEntry) -> Vec<String> {
    let mut problems = Vec::new();
    if scim.groups.is_empty() {
        return problems;
    }
    let declared = crate::roles::declared_roles(metadata);
    let update = users
        .update_permissions
        .iter()
        .find(|entry| entry.role == scim.role)
        .map(|entry| &entry.permission);
    let Some(update) = update else {
        problems.push(format!(
            "scim.groups need scim.role `{}` to update user_role on {USERS_SCHEMA}.{USERS_TABLE}: joining or leaving a group changes a person's role",
            scim.role
        ));
        return problems;
    };
    let selects = crate::roles::select_permissions(
        &metadata.inherited_roles,
        &users.select_permissions,
        &scim.role,
    );
    // A group's members are every person with its role; a limit would cut
    // that list short, and a replacement would never see who is past it.
    if let Some(limit) = selects.iter().find_map(|select| select.limit) {
        problems.push(format!(
            "scim.groups need the select permission of scim.role `{}` on {USERS_SCHEMA}.{USERS_TABLE} without a limit (it has {limit}): a group's members are everybody with its role",
            scim.role
        ));
    }
    let mut names: Vec<String> = Vec::new();
    let mut roles: Vec<&str> = Vec::new();
    for group in &scim.groups {
        let name = group.name.trim();
        let role = group.role.as_str();
        if name.is_empty() || role.trim().is_empty() {
            problems.push("scim.groups: every group needs a name and a role".to_string());
            continue;
        }
        // The provider matches a group by its display name, whatever its case.
        if names.contains(&name.to_lowercase()) {
            problems.push(format!(
                "scim.groups name `{name}` twice: the provider could not tell the groups apart"
            ));
        }
        names.push(name.to_lowercase());
        if roles.contains(&role) {
            problems.push(format!(
                "scim.groups give role `{role}` to two groups: a person has one role, so leaving one would take them out of both"
            ));
        }
        roles.push(role);
        if !declared.contains(role) {
            problems.push(format!(
                "scim.groups `{name}` gives role `{role}`, which this deployment does not declare: its members could do nothing"
            ));
        }
        if role == scim.role {
            problems.push(format!(
                "scim.groups `{name}` gives scim.role `{role}`: a member of the group could provision people"
            ));
        }
        if scim.default_role.as_deref() == Some(role) {
            problems.push(format!(
                "scim.groups `{name}` gives scim.default_role `{role}`: leaving the group gives the same role, so nobody could leave it"
            ));
        }
        if let Some(why) = cannot_set(update, Some(role)) {
            problems.push(format!(
                "scim.groups `{name}` gives role `{role}`, and scim.role `{}` could not set it on {USERS_SCHEMA}.{USERS_TABLE}: {why}",
                scim.role
            ));
        }
        if reading(&update.filter, Some(role)).refuses() {
            problems.push(format!(
                "scim.groups `{name}` gives role `{role}`, and the update filter of scim.role `{}` excludes people with it: nobody could leave the group",
                scim.role
            ));
        }
        if !selects.is_empty()
            && selects
                .iter()
                .all(|select| reading(&select.filter, Some(role)).refuses())
        {
            problems.push(format!(
                "scim.groups `{name}` gives role `{role}`, and the select filter of scim.role `{}` excludes people with it: the group's members could not be listed",
                scim.role
            ));
        }
    }
    // Leaving a group gives the default role back.
    let fallback = match scim.default_role.as_deref() {
        Some(role) => format!("scim.default_role `{role}`"),
        None => "no role, as scim.default_role is unset".to_string(),
    };
    if let Some(why) = cannot_set(update, scim.default_role.as_deref()) {
        problems.push(format!(
            "leaving a scim group gives {fallback}, and scim.role `{}` could not set it on {USERS_SCHEMA}.{USERS_TABLE}: {why}",
            scim.role
        ));
    }
    // ...and the provider must still see the person afterwards: a change
    // is kept only when the update returns everybody it was meant for.
    if !selects.is_empty()
        && selects
            .iter()
            .all(|select| reading(&select.filter, scim.default_role.as_deref()).refuses())
    {
        problems.push(format!(
            "leaving a scim group gives {fallback}, and the select filter of scim.role `{}` excludes people with it: nobody could be seen leaving",
            scim.role
        ));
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
    let unauthorized_role = unauthorized_role?;
    if unauthorized_role == scim.role {
        return Some(format!(
            "scim.role `{}` is DONAT_GRAPHQL_UNAUTHORIZED_ROLE: anybody could provision people. Name a role only the provider's access key is issued for",
            scim.role
        ));
    }
    scim.group_of_role(unauthorized_role).map(|group| {
        format!(
            "scim.groups `{}` gives `{unauthorized_role}`, which is DONAT_GRAPHQL_UNAUTHORIZED_ROLE: a group is a role a person is given, never what anybody is without signing in",
            group.name
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_check_is_read_for_the_role_alone() {
        let bounded = json!({ "_or": [
            { "user_role": { "_is_null": true } },
            { "user_role": { "_nin": ["operator", "provisioner"] } }
        ] });
        assert_eq!(reading(&bounded, Some("engineer")), Truth::Yes);
        assert_eq!(reading(&bounded, Some("operator")), Truth::No);
        assert_eq!(reading(&bounded, None), Truth::Yes);
        // SQL's null: neither equal nor unequal.
        assert!(reading(&json!({ "user_role": { "_neq": "operator" } }), None).refuses());
        assert!(reading(&json!({ "_not": { "user_role": { "_eq": "x" } } }), None).refuses());
        assert_eq!(reading(&json!({}), Some("x")), Truth::Yes);
        // What depends on anything else cannot be told, and refuses nothing.
        for unknown in [
            json!({ "tenant_id": { "_eq": "X-Donat-Tenant-Id" } }),
            json!({ "user_role": { "_eq": "X-Donat-Role" } }),
            json!({ "user_role": { "_like": "eng%" } }),
        ] {
            assert_eq!(
                reading(&unknown, Some("engineer")),
                Truth::Unknown,
                "{unknown}"
            );
        }
        assert_eq!(
            reading(
                &json!({ "_and": [{ "tenant_id": { "_eq": "t" } }, { "user_role": { "_eq": "x" } }] }),
                Some("y")
            ),
            Truth::No
        );
    }

    #[test]
    fn a_group_cannot_be_the_unauthorized_role() {
        let mut metadata: Metadata =
            serde_json::from_value(json!({ "version": 3, "sources": [] })).expect("metadata");
        metadata.scim = Some(ScimMetadata {
            role: "provisioner".to_string(),
            default_role: None,
            groups: vec![ScimGroup {
                name: "Everyone".to_string(),
                role: "anonymous".to_string(),
            }],
        });
        let problem = unauthorized_problem(&metadata, Some("anonymous")).expect("refused");
        assert!(
            problem.contains("scim.groups `Everyone` gives `anonymous`"),
            "{problem}"
        );
        assert!(unauthorized_problem(&metadata, Some("guest")).is_none());
        assert!(unauthorized_problem(&metadata, Some("provisioner")).is_some());
        assert!(unauthorized_problem(&metadata, None).is_none());
    }
}
