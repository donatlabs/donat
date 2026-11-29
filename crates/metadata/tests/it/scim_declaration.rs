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
