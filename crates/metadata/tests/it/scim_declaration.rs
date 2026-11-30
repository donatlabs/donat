//! `scim.yaml` (ADR api-surfaces/032): what a deployment must grant the
//! provider's role before an identity provider may provision anybody, refused
//! at load rather than discovered one failed provisioning at a time.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use donat_metadata::{LoadError, load_metadata_dir};

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A deployment tracking `donat.auth_user` with `users` as the table's
/// permissions, and `scim` as `scim.yaml`.
fn deployment(users: &str, scim: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "donat_metadata_scim_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(
        dir.join("databases/databases.yaml"),
        format!(
            "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url: postgres://unused\n  tables:\n    - table: {{ schema: donat, name: auth_user }}\n{users}"
        ),
    )
    .unwrap();
    std::fs::write(dir.join("scim.yaml"), scim).unwrap();
    dir
}

/// The provider's select permission, and `extra` permissions after it.
fn select(extra: &str) -> String {
    format!(
        "      select_permissions:
        - role: provisioner
          permission:
            columns: [user_id, user_email, user_alias, user_role, blocked, created_at, updated_at]
            filter: {{}}
            allow_aggregations: true
{extra}"
    )
}

const INSERT: &str = "      insert_permissions:
        - role: provisioner
          permission: { columns: [user_email, user_alias, user_role, blocked], check: {} }
";

/// A role a provisioned person may be given: it holds a permission.
const EMPLOYEE: &str = "        - role: employee
          permission: { columns: [user_id], filter: {} }
";

#[track_caller]
fn refused(dir: PathBuf, expected: &str) {
    match load_metadata_dir(&dir) {
        Err(LoadError::Scim { message, .. }) => {
            assert!(
                message.contains(expected),
                "expected: {expected}\nsaid: {message}"
            );
        }
        other => panic!("expected a scim refusal, got {other:?}"),
    }
}

#[test]
fn a_complete_declaration_loads() {
    let dir = deployment(
        &format!("{}{INSERT}", select(EMPLOYEE)),
        "role: provisioner\ndefault_role: employee\n",
    );
    let metadata = load_metadata_dir(&dir).expect("loads");
    let scim = metadata.scim.expect("declared");
    assert_eq!(scim.role, "provisioner");
    assert_eq!(scim.default_role.as_deref(), Some("employee"));
}

#[test]
fn the_provider_role_needs_to_read_a_user_and_count_them() {
    refused(
        deployment(
            &select("").replace("allow_aggregations: true", "allow_aggregations: false"),
            "role: provisioner\n",
        ),
        "scim.role `provisioner` needs allow_aggregations on donat.auth_user",
    );
    refused(
        deployment(
            &select("").replace(", user_alias", ""),
            "role: provisioner\n",
        ),
        "scim.role `provisioner` cannot select user_alias on donat.auth_user",
    );
    refused(
        deployment(
            &select("").replace("role: provisioner", "role: operator"),
            "role: provisioner\n",
        ),
        "scim.role `provisioner` has no select permission on donat.auth_user",
    );
}

#[test]
fn a_default_role_is_declared_and_can_be_given() {
    refused(
        deployment(
            &format!("{}{INSERT}", select("")),
            "role: provisioner\ndefault_role: employee\n",
        ),
        "scim.default_role `employee` is not a role this deployment declares",
    );
    refused(
        deployment(
            &select(EMPLOYEE),
            "role: provisioner\ndefault_role: employee\n",
        ),
        "scim.default_role `employee` is given on insert, and scim.role `provisioner` cannot insert user_role",
    );
}

#[test]
fn the_users_table_is_tracked() {
    let dir = deployment("", "role: provisioner\n");
    std::fs::write(
        dir.join("databases/databases.yaml"),
        "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url: postgres://unused\n  tables: []\n",
    )
    .unwrap();
    refused(dir, "scim.yaml needs donat.auth_user tracked");
}

#[test]
fn an_unknown_key_is_refused() {
    let dir = deployment(&select(""), "role: provisioner\ntoken: abc\n");
    assert!(matches!(
        load_metadata_dir(&dir),
        Err(LoadError::Yaml { .. })
    ));
}

#[test]
fn the_provider_role_is_not_given_to_the_people_it_creates() {
    refused(
        deployment(
            &format!("{}{INSERT}", select("")),
            "role: provisioner\ndefault_role: provisioner\n",
        ),
        "scim.default_role is scim.role `provisioner`",
    );
}

#[test]
fn an_inherited_provider_role_reads_through_the_roles_it_is_built_of() {
    let dir = deployment(&select(""), "role: provider\n");
    std::fs::write(
        dir.join("inherited_roles.yaml"),
        "- role_name: provider\n  role_set: [provisioner]\n",
    )
    .unwrap();
    let metadata = load_metadata_dir(&dir).expect("an inherited role holds its parts' permissions");
    assert_eq!(metadata.scim.expect("declared").role, "provider");
}

/// Groups (ADR api-surfaces/035): the provider's update permission, bounded
/// the way the default deployment bounds it, and two roles a group may give.
const BOUND: &str = "{ _or: [ { user_role: { _is_null: true } }, { user_role: { _nin: [operator, provisioner] } } ] }";

fn update(columns: &str, check: &str) -> String {
    format!(
        "      update_permissions:
        - role: provisioner
          permission:
            columns: [{columns}]
            filter: {BOUND}
            check: {check}
"
    )
}

/// `engineer` and `designer` hold a permission, so they are declared.
const STAFF: &str = "        - role: engineer
          permission: { columns: [user_id], filter: {} }
        - role: designer
          permission: { columns: [user_id], filter: {} }
";

const ALL: &str = "user_email, user_alias, user_role, blocked";

fn grouped(update: &str) -> String {
    format!("{}{INSERT}{update}", select(&format!("{EMPLOYEE}{STAFF}")))
}

const GROUPS: &str = "role: provisioner
default_role: employee
groups:
  - { name: Engineering, role: engineer }
  - { name: Design, role: designer }
";

#[test]
fn declared_groups_load() {
    let dir = deployment(&grouped(&update(ALL, BOUND)), GROUPS);
    let scim = load_metadata_dir(&dir)
        .expect("loads")
        .scim
        .expect("declared");
    assert_eq!(scim.groups.len(), 2);
    assert_eq!(
        scim.group_of_role("designer").map(|g| g.name.as_str()),
        Some("Design")
    );
}

#[test]
fn a_group_gives_a_declared_role_once_under_one_name() {
    let users = grouped(&update(ALL, BOUND));
    refused(
        deployment(
            &users,
            "role: provisioner\ndefault_role: employee\ngroups:\n  - { name: Sales, role: seller }\n",
        ),
        "scim.groups `Sales` gives role `seller`, which this deployment does not declare",
    );
    refused(
        deployment(
            &users,
            "role: provisioner\ndefault_role: employee\ngroups:\n  - { name: Engineering, role: engineer }\n  - { name: Platform, role: engineer }\n",
        ),
        "scim.groups give role `engineer` to two groups",
    );
    refused(
        deployment(
            &users,
            "role: provisioner\ndefault_role: employee\ngroups:\n  - { name: Engineering, role: engineer }\n  - { name: engineering, role: designer }\n",
        ),
        "scim.groups name `engineering` twice",
    );
    refused(
        deployment(
            &users,
            "role: provisioner\ndefault_role: employee\ngroups:\n  - { name: '', role: engineer }\n",
        ),
        "scim.groups: every group needs a name and a role",
    );
    let dir = deployment(
        &users,
        "role: provisioner\ngroups:\n  - { name: E, role: engineer, extra: 1 }\n",
    );
    assert!(matches!(
        load_metadata_dir(&dir),
        Err(LoadError::Yaml { .. })
    ));
}

#[test]
fn a_group_never_gives_the_providers_role_or_the_default_one() {
    let users = grouped(&update(ALL, "{}"));
    refused(
        deployment(
            &users,
            "role: provisioner\ndefault_role: employee\ngroups:\n  - { name: Provisioners, role: provisioner }\n",
        ),
        "scim.groups `Provisioners` gives scim.role `provisioner`: a member of the group could provision people",
    );
    refused(
        deployment(
            &users,
            "role: provisioner\ndefault_role: employee\ngroups:\n  - { name: Everyone, role: employee }\n",
        ),
        "scim.groups `Everyone` gives scim.default_role `employee`: leaving the group gives the same role",
    );
}

#[test]
fn a_group_gives_only_a_role_the_update_permission_could_set() {
    // No update permission at all.
    refused(
        deployment(&grouped(""), GROUPS),
        "scim.groups need scim.role `provisioner` to update user_role on donat.auth_user",
    );
    // An update permission without the column: the default deployment's.
    refused(
        deployment(
            &grouped(&update("user_email, user_alias, blocked", BOUND)),
            GROUPS,
        ),
        "scim.groups `Engineering` gives role `engineer`, and scim.role `provisioner` could not set it on donat.auth_user: it cannot update user_role",
    );
    // A check that admits other roles only.
    refused(
        deployment(
            &grouped(&update(ALL, "{ user_role: { _in: [engineer, employee] } }")),
            GROUPS,
        ),
        "scim.groups `Design` gives role `designer`, and scim.role `provisioner` could not set it on donat.auth_user: its check refuses user_role `designer`",
    );
    // A preset decides the value, and it is another one.
    let preset = update(ALL, BOUND).replace(
        "            check:",
        "            set: { user_role: employee }\n            check:",
    );
    refused(
        deployment(&grouped(&preset), GROUPS),
        "its preset sets user_role to \"employee\", never `engineer`",
    );
    // An update filter that hides the group's members: nobody could leave it.
    let hidden = update(ALL, "{}").replace(
        &format!("filter: {BOUND}"),
        "filter: { user_role: { _neq: designer } }",
    );
    refused(
        deployment(&grouped(&hidden), GROUPS),
        "the update filter of scim.role `provisioner` excludes people with it: nobody could leave the group",
    );
    // A select filter that hides them: the members could not be listed.
    let users = grouped(&update(ALL, "{}")).replacen(
        "filter: {}",
        "filter: { user_role: { _nin: [designer] } }",
        1,
    );
    refused(
        deployment(&users, GROUPS),
        "the select filter of scim.role `provisioner` excludes people with it: the group's members could not be listed",
    );
    // Leaving a group gives the default role back, which the check must admit.
    let groups_only = update(ALL, "{ user_role: { _in: [engineer, designer] } }");
    refused(
        deployment(&grouped(&groups_only), GROUPS),
        "leaving a scim group gives scim.default_role `employee`, and scim.role `provisioner` could not set it on donat.auth_user: its check refuses user_role `employee`",
    );
    refused(
        deployment(
            &grouped(&groups_only),
            "role: provisioner\ngroups:\n  - { name: Engineering, role: engineer }\n",
        ),
        "leaving a scim group gives no role, as scim.default_role is unset",
    );
}

#[test]
fn groups_need_every_member_listed_and_a_leaver_still_seen() {
    // A limit would cut a group's members short.
    let limited = grouped(&update(ALL, BOUND)).replacen(
        "allow_aggregations: true",
        "allow_aggregations: true\n            limit: 50",
        1,
    );
    refused(
        deployment(&limited, GROUPS),
        "scim.groups need the select permission of scim.role `provisioner` on donat.auth_user without a limit (it has 50)",
    );
    // A select filter that hides the default role: a leaver vanishes.
    let users = grouped(&update(ALL, "{}")).replacen(
        "filter: {}",
        "filter: { user_role: { _in: [engineer, designer] } }",
        1,
    );
    refused(
        deployment(&users, GROUPS),
        "leaving a scim group gives scim.default_role `employee`, and the select filter of scim.role `provisioner` excludes people with it",
    );
}

#[test]
fn a_check_that_depends_on_more_than_the_role_is_left_to_the_request() {
    let dir = deployment(
        &grouped(&update(ALL, "{ tenant_id: { _eq: X-Donat-Tenant-Id } }")),
        GROUPS,
    );
    assert!(load_metadata_dir(&dir).is_ok());
}
