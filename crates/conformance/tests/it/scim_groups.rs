//! SCIM Groups (ADR api-surfaces/035): the groups `scim.yaml` declares, each a
//! role. An identity provider lists them and changes who is in one; joining a
//! group gives a person its role, leaving it gives `default_role` back, and
//! each change is one GraphQL update under the provider's own permissions on
//! `donat.auth_user`. Every case drives the engine as the provider does: with
//! an access key issued at deploy time for the service account of the role
//! `scim.yaml` names.

use donat_conformance::browser::{client, cookie_pair};
use donat_conformance::{Running, Suite, engine_binary};
use serde_json::{Value as Json, json};

const SESSION_KEY: &str = "conformance-session-signing-key-0123456789abcdef";
const PUBLIC_URL: &str = "http://127.0.0.1:0";
const PASSWORD: &str = "correct horse battery staple";
const GROUP: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";
const PATCH: &str = "urn:ietf:params:scim:api:messages:2.0:PatchOp";
const ERROR: &str = "urn:ietf:params:scim:api:messages:2.0:Error";

/// A running deployment with groups declared, and the provider's access key.
struct Stand {
    s: Running,
    key: String,
}

fn stand(name: &str) -> Stand {
    stand_with(name, "scim/groups_setup.yaml")
}

fn stand_with(name: &str, setup: &str) -> Stand {
    let s = Suite::new(name)
        .no_authentication()
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY)
        .start();
    s.setup_v1q(setup);
    s.set_scim(json!({
        "role": "provisioner",
        "default_role": "employee",
        "groups": [
            { "name": "Engineering", "role": "engineer" },
            { "name": "Design", "role": "designer" }
        ]
    }));
    // The provider's service account and its key, as an operator issues them.
    donat_auth(
        &s,
        &[
            "user",
            "--email",
            "scim@example.test",
            "--role",
            "provisioner",
        ],
        None,
    );
    let printed = donat_auth(
        &s,
        &[
            "key",
            "--email",
            "scim@example.test",
            "--name",
            "identity-provider",
        ],
        None,
    );
    let key = printed
        .lines()
        .find_map(|line| line.strip_prefix("key: "))
        .unwrap_or_else(|| panic!("a key in {printed:?}"))
        .to_string();
    Stand { s, key }
}

/// `donat auth …` against the suite's database, the way an operator runs it.
fn donat_auth(s: &Running, args: &[&str], stdin: Option<&str>) -> String {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(engine_binary())
        .arg("auth")
        .args(args)
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL)
        .env("DONAT_AUTH_SESSION_KEY", SESSION_KEY)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("running donat auth");
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("writing stdin");
    }
    let output = child.wait_with_output().expect("donat auth exits");
    assert!(
        output.status.success(),
        "donat auth {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

impl Stand {
    /// One SCIM request with the provider's key: status and body.
    fn scim(&self, method: &str, path: &str, body: Option<Json>) -> (u16, Json) {
        let url = format!("{}/scim/v2{path}", self.s.base_url());
        let mut request = client()
            .request(method.parse().expect("a method"), url)
            .bearer_auth(&self.key);
        if let Some(body) = body {
            request = request
                .header("Content-Type", "application/scim+json")
                .body(body.to_string());
        }
        let response = request.send().expect("send");
        let status = response.status().as_u16();
        let text = response.text().expect("a body");
        let body = if text.is_empty() {
            Json::Null
        } else {
            serde_json::from_str(&text).expect("JSON")
        };
        (status, body)
    }

    fn patch(&self, group: &str, operations: Json) -> (u16, Json) {
        self.scim(
            "PATCH",
            &format!("/Groups/{group}"),
            Some(json!({ "schemas": [PATCH], "Operations": operations })),
        )
    }

    fn db(&self) -> postgres::Client {
        postgres::Client::connect(self.s.db_url(), postgres::NoTls).expect("connect")
    }

    /// A person with `role`, as an operator or an earlier sync left them: their id.
    fn person(&self, email: &str, role: &str) -> String {
        self.db()
            .query_one(
                "INSERT INTO donat.auth_user (user_email, user_role) VALUES ($1, $2) RETURNING user_id",
                &[&email, &role],
            )
            .expect("seed a person")
            .get(0)
    }

    /// A person with `role` and the display name `alias`: their id.
    fn person_named(&self, email: &str, role: &str, alias: &str) -> String {
        self.db()
            .query_one(
                "INSERT INTO donat.auth_user (user_email, user_role, user_alias) VALUES ($1, $2, $3) RETURNING user_id",
                &[&email, &role, &alias],
            )
            .expect("seed a person")
            .get(0)
    }

    /// The role the engine keeps for `id`.
    fn role(&self, id: &str) -> Option<String> {
        self.db()
            .query_one(
                "SELECT user_role FROM donat.auth_user WHERE user_id = $1",
                &[&id],
            )
            .expect("read the person")
            .get(0)
    }

    /// The ids of a group's members, as the provider reads them.
    fn members(&self, group: &str) -> Vec<String> {
        let (status, body) = self.scim("GET", &format!("/Groups/{group}"), None);
        assert_eq!(status, 200, "{body}");
        let mut ids: Vec<String> = body["members"]
            .as_array()
            .expect("members")
            .iter()
            .map(|member| member["value"].as_str().expect("an id").to_string())
            .collect();
        ids.sort();
        ids
    }
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

#[test]
fn a_provider_lists_and_reads_the_declared_groups() {
    let st = stand("scim_groups_read");
    let ada = st.person("ada@example.test", "engineer");
    let grace = st.person("grace@example.test", "employee");

    let (status, list) = st.scim("GET", "/Groups", None);
    assert_eq!(status, 200, "{list}");
    assert_eq!(list["totalResults"], json!(2));
    let engineering = &list["Resources"][0];
    assert_eq!(engineering["schemas"], json!([GROUP]));
    assert_eq!(engineering["id"], json!("engineer"));
    assert_eq!(engineering["displayName"], json!("Engineering"));
    assert_eq!(
        engineering["members"],
        json!([{
            "value": ada,
            "display": "ada@example.test",
            "$ref": format!("/scim/v2/Users/{ada}"),
            "type": "User"
        }])
    );
    assert_eq!(
        engineering["meta"],
        json!({ "resourceType": "Group", "location": "/scim/v2/Groups/engineer" })
    );
    assert_eq!(list["Resources"][1]["members"], json!([]));

    // Found by display name, whatever its case, and by id.
    let (status, found) = st.scim(
        "GET",
        "/Groups?filter=displayName%20eq%20%22design%22&excludedAttributes=members",
        None,
    );
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["totalResults"], json!(1));
    assert_eq!(found["Resources"][0]["id"], json!("designer"));
    assert!(found["Resources"][0].get("members").is_none(), "{found}");
    let (_, by_id) = st.scim("GET", "/Groups?filter=id%20eq%20%22engineer%22", None);
    assert_eq!(by_id["Resources"][0]["displayName"], json!("Engineering"));
    let (_, none) = st.scim("GET", "/Groups?filter=displayName%20eq%20%22Sales%22", None);
    assert_eq!(
        (none["totalResults"].clone(), none["Resources"].clone()),
        (json!(0), json!([]))
    );
    // Entra ID asks whether somebody is in a group by id and member.
    let asked = |group: &str, member: &str| {
        let (status, body) = st.scim(
            "GET",
            &format!(
                "/Groups?filter=id%20eq%20%22{group}%22%20and%20members%20eq%20%22{member}%22&excludedAttributes=members"
            ),
            None,
        );
        assert_eq!(status, 200, "{body}");
        body["totalResults"].clone()
    };
    assert_eq!(asked("engineer", &ada), json!(1));
    assert_eq!(asked("designer", &ada), json!(0));
    assert_eq!(asked("engineer", &grace), json!(0));
    assert_eq!(asked("engineer", "nobody"), json!(0));
    let (status, bad) = st.scim("GET", "/Groups?filter=externalId%20eq%20%22x%22", None);
    assert_eq!(status, 400, "{bad}");
    assert_eq!(bad["scimType"], json!("invalidFilter"));
    assert_eq!(
        bad["detail"],
        json!(
            "only `displayName eq \"…\"`, `id eq \"…\"` and `members eq \"…\"`, alone or joined by `and`, are served"
        )
    );
    // Asking for a member's value is asking for the members.
    let (_, only_values) = st.scim("GET", "/Groups/engineer?attributes=members.value", None);
    assert_eq!(only_values["members"][0]["value"], json!(ada));

    // One group, and a group nobody declared.
    let (status, one) = st.scim("GET", "/Groups/engineer", None);
    assert_eq!(
        (status, one["members"][0]["value"].clone()),
        (200, json!(ada))
    );
    let (status, missing) = st.scim("GET", "/Groups/seller", None);
    assert_eq!(status, 404, "{missing}");
    assert_eq!(
        missing,
        json!({ "schemas": [ERROR], "status": "404", "detail": "no group with id seller" })
    );

    // A User says which group they are in, and nothing for nobody's.
    let (_, user) = st.scim("GET", &format!("/Users/{ada}"), None);
    assert_eq!(
        user["groups"],
        json!([{ "value": "engineer", "display": "Engineering", "$ref": "/scim/v2/Groups/engineer", "type": "direct" }])
    );
    let (_, user) = st.scim("GET", &format!("/Users/{grace}"), None);
    assert!(user.get("groups").is_none(), "{user}");

    // The discovery documents list Group, and say groups are declared.
    let (_, types) = st.scim("GET", "/ResourceTypes", None);
    assert_eq!(types["totalResults"], json!(2));
    assert_eq!(types["Resources"][1]["endpoint"], json!("/Groups"));
    let (status, group_type) = st.scim("GET", "/ResourceTypes/Group", None);
    assert_eq!((status, group_type["schema"].clone()), (200, json!(GROUP)));
    let (status, schema) = st.scim("GET", &format!("/Schemas/{GROUP}"), None);
    assert_eq!((status, schema["name"].clone()), (200, json!("Group")));
    let (_, config) = st.scim("GET", "/ServiceProviderConfig", None);
    let groups =
        &config["urn:donat:params:scim:schemas:extension:2.0:ServiceProviderConfig"]["groups"];
    assert_eq!(
        (
            groups["supported"].clone(),
            groups["create"].clone(),
            groups["delete"].clone()
        ),
        (json!(true), json!(false), json!(false)),
        "{config}"
    );
    assert_eq!(
        groups["declared"][1],
        json!({ "id": "designer", "displayName": "Design", "role": "designer" })
    );
}

#[test]
fn entra_adds_a_member_then_removes_them_and_they_fall_back_to_the_default_role() {
    let st = stand("scim_groups_entra");
    let ada = st.person("ada@example.test", "employee");

    let (status, added) = st.patch(
        "engineer",
        json!([{ "op": "Add", "path": "members", "value": [{ "value": ada }] }]),
    );
    assert_eq!(status, 200, "{added}");
    assert_eq!(added["members"][0]["value"], json!(ada));
    assert_eq!(st.role(&ada).as_deref(), Some("engineer"));

    // Adding them again changes nothing.
    let (status, _) = st.patch(
        "engineer",
        json!([{ "op": "Add", "path": "members", "value": [{ "value": ada }] }]),
    );
    assert_eq!(status, 200);
    assert_eq!(st.role(&ada).as_deref(), Some("engineer"));

    let (status, removed) = st.patch(
        "engineer",
        json!([{ "op": "Remove", "path": format!("members[value eq \"{ada}\"]") }]),
    );
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["members"], json!([]));
    assert_eq!(st.role(&ada).as_deref(), Some("employee"));

    // Removed from a group they are not in: nothing changes.
    let (status, _) = st.patch(
        "designer",
        json!([{ "op": "Remove", "path": format!("members[value eq \"{ada}\"]") }]),
    );
    assert_eq!(status, 200);
    assert_eq!(st.role(&ada).as_deref(), Some("employee"));
}

#[test]
fn okta_replaces_the_members_and_a_person_moves_between_groups() {
    let st = stand("scim_groups_okta");
    let ada = st.person("ada@example.test", "employee");
    let grace = st.person("grace@example.test", "employee");
    let linus = st.person("linus@example.test", "employee");

    // Okta: replace, without a path, repeating the group's name.
    let (status, replaced) = st.patch(
        "engineer",
        json!([{ "op": "replace", "value": {
            "id": "engineer",
            "displayName": "Engineering",
            "members": [{ "value": ada }, { "value": grace }]
        } }]),
    );
    assert_eq!(status, 200, "{replaced}");
    assert_eq!(
        st.members("engineer"),
        sorted(vec![ada.clone(), grace.clone()])
    );

    // A whole replacement: whoever is left out leaves, whoever is new joins.
    let (status, put) = st.scim(
        "PUT",
        "/Groups/engineer",
        Some(json!({
            "schemas": [GROUP],
            "displayName": "Engineering",
            "members": [{ "value": grace }, { "value": linus }]
        })),
    );
    assert_eq!(status, 200, "{put}");
    assert_eq!(
        st.members("engineer"),
        sorted(vec![grace.clone(), linus.clone()])
    );
    assert_eq!(st.role(&ada).as_deref(), Some("employee"));
    assert_eq!(st.role(&linus).as_deref(), Some("engineer"));

    // A PUT that leaves members out leaves them as they are.
    let (status, _) = st.scim(
        "PUT",
        "/Groups/engineer",
        Some(json!({ "displayName": "Engineering" })),
    );
    assert_eq!(status, 200);
    assert_eq!(st.members("engineer").len(), 2);

    // Grace joins Design: she is in one group, the one she joined last.
    let (status, _) = st.patch(
        "designer",
        json!([{ "op": "add", "path": "members", "value": [{ "value": grace }] }]),
    );
    assert_eq!(status, 200);
    assert_eq!(st.role(&grace).as_deref(), Some("designer"));
    assert_eq!(st.members("engineer"), vec![linus.clone()]);
    assert_eq!(st.members("designer"), vec![grace.clone()]);
    let (_, user) = st.scim("GET", &format!("/Users/{grace}"), None);
    assert_eq!(user["groups"][0]["value"], json!("designer"));

    // Engineering removing her now changes nothing: she has left it already.
    let (status, _) = st.patch(
        "engineer",
        json!([{ "op": "remove", "path": "members", "value": [{ "value": grace }] }]),
    );
    assert_eq!(status, 200);
    assert_eq!(st.role(&grace).as_deref(), Some("designer"));

    // Everybody out of Engineering at once.
    let (status, emptied) = st.patch("engineer", json!([{ "op": "remove", "path": "members" }]));
    assert_eq!((status, emptied["members"].clone()), (200, json!([])));
    assert_eq!(st.role(&linus).as_deref(), Some("employee"));
}

#[test]
fn a_group_change_never_reaches_an_operator_and_groups_are_not_created_here() {
    let st = stand("scim_groups_refused");
    let operator = st.person("root@example.test", "operator");
    let ada = st.person("ada@example.test", "employee");

    // The operator's row is outside the provider's permissions: refused,
    // and nothing is written — not even for the person beside them.
    let (status, refused) = st.patch(
        "engineer",
        json!([{ "op": "add", "path": "members", "value": [{ "value": ada }, { "value": operator }] }]),
    );
    assert_eq!(status, 400, "{refused}");
    assert_eq!(
        refused,
        json!({
            "schemas": [ERROR],
            "status": "400",
            "scimType": "invalidValue",
            "detail": format!("no person with id {operator} that this role may change")
        })
    );
    assert_eq!(st.role(&operator).as_deref(), Some("operator"));
    assert_eq!(st.role(&ada).as_deref(), Some("employee"));
    // Nor can a removal demote them: they are in no group the provider sees.
    let (status, _) = st.patch(
        "engineer",
        json!([{ "op": "remove", "path": format!("members[value eq \"{operator}\"]") }]),
    );
    assert_eq!(status, 200);
    assert_eq!(st.role(&operator).as_deref(), Some("operator"));

    // Groups are declared: never created, deleted or renamed by the provider.
    let (status, created) = st.scim(
        "POST",
        "/Groups",
        Some(json!({ "schemas": [GROUP], "displayName": "Sales" })),
    );
    assert_eq!(status, 403, "{created}");
    assert_eq!(
        created,
        json!({
            "schemas": [ERROR],
            "status": "403",
            "detail": "groups are declared in scim.yaml: a provider changes who is in one, never which groups there are"
        })
    );
    let (status, deleted) = st.scim("DELETE", "/Groups/engineer", None);
    assert_eq!((status, deleted["status"].clone()), (403, json!("403")));
    let (status, renamed) = st.patch(
        "engineer",
        json!([{ "op": "replace", "path": "displayName", "value": "Platform" }]),
    );
    assert_eq!(status, 400, "{renamed}");
    assert_eq!(
        renamed,
        json!({
            "schemas": [ERROR],
            "status": "400",
            "scimType": "mutability",
            "detail": "the group `Engineering` is named in scim.yaml; its name is not changed over SCIM"
        })
    );

    // Another role's key is not the provider, even for Groups.
    donat_auth(
        &st.s,
        &["user", "--email", "op@example.test", "--role", "operator"],
        None,
    );
    let printed = donat_auth(
        &st.s,
        &["key", "--email", "op@example.test", "--name", "ci"],
        None,
    );
    let operator_key = printed
        .lines()
        .find_map(|line| line.strip_prefix("key: "))
        .expect("a key")
        .to_string();
    let response = client()
        .get(format!("{}/scim/v2/Groups", st.s.base_url()))
        .bearer_auth(operator_key)
        .send()
        .expect("send");
    assert_eq!(response.status().as_u16(), 403);
}

#[test]
fn a_persons_session_ends_when_a_group_change_gives_them_another_role() {
    let st = stand("scim_groups_session");
    let base = st.s.base_url();
    donat_auth(
        &st.s,
        &["user", "--email", "ada@example.test", "--role", "employee"],
        None,
    );
    donat_auth(
        &st.s,
        &[
            "set-password",
            "--email",
            "ada@example.test",
            "--no-change-required",
        ],
        Some(&format!("{PASSWORD}\n")),
    );
    let login = client()
        .post(format!("{base}/auth/login"))
        .json(&json!({ "email": "ada@example.test", "password": PASSWORD }))
        .send()
        .expect("the engine responds");
    assert_eq!(login.status().as_u16(), 200);
    let cookie = cookie_pair(&login, "donat_session").expect("a session");
    let own_row = || -> Json {
        client()
            .post(format!("{base}/v1/graphql"))
            .header(reqwest::header::COOKIE, &cookie)
            .json(&json!({ "query": "{ donat_auth_user { user_id } }" }))
            .send()
            .expect("graphql responds")
            .json()
            .expect("JSON")
    };
    let answered = own_row();
    let ada = answered["data"]["donat_auth_user"][0]["user_id"]
        .as_str()
        .unwrap_or_else(|| panic!("the session answers: {answered}"))
        .to_string();

    let (status, _) = st.patch(
        "engineer",
        json!([{ "op": "add", "path": "members", "value": [{ "value": ada }] }]),
    );
    assert_eq!(status, 200);
    // The session was for `employee`, and the row now says `engineer`: it
    // ends on the next request, and she signs in again for the new role.
    let refused = own_row();
    assert_eq!(
        refused["errors"][0]["extensions"]["code"],
        json!("invalid-jwt"),
        "{refused}"
    );
    let again = client()
        .post(format!("{base}/auth/login"))
        .json(&json!({ "email": "ada@example.test", "password": PASSWORD }))
        .send()
        .expect("the engine responds");
    assert_eq!(again.status().as_u16(), 200);
    let body: Json = again.json().expect("JSON");
    assert!(body.to_string().contains("engineer"), "{body}");
}

#[test]
fn every_group_change_is_journalled() {
    let st = stand("scim_groups_journal");
    st.s.set_mcp_metadata(
        serde_yaml::from_str::<donat_metadata::McpMetadata>(
            "journal:\n  permissions:\n    - { role: operator, rows: shared }\n",
        )
        .expect("mcp.yaml parses"),
    );
    let ada = st.person("ada@example.test", "employee");
    let mut watch = crate::scim::Watch::new(&st.s);
    let (status, _) = st.patch(
        "engineer",
        json!([{ "op": "add", "path": "members", "value": [{ "value": ada }] }]),
    );
    assert_eq!(status, 200);
    let (status, _) = st.scim("POST", "/Groups", Some(json!({ "displayName": "Sales" })));
    assert_eq!(status, 403);
    let rows = watch.journalled(2);
    let scim: Vec<_> = rows
        .iter()
        .filter(|row| row.1.contains("/Groups"))
        .map(|row| (row.1.as_str(), row.2.as_str(), row.3.as_str()))
        .collect();
    assert_eq!(
        scim,
        vec![
            ("scim PATCH /Groups/{id}", "provisioner", "ok"),
            ("scim POST /Groups", "provisioner", "refused"),
        ],
        "{rows:?}"
    );
}

/// The update filter is narrower than the select filter: the provider sees a
/// `frozen` person it may not change. A change that reaches them is refused
/// whole — nobody beside them moves either — and a removal that does not
/// happen is never answered as done.
#[test]
fn a_group_change_the_update_permission_does_not_cover_is_kept_for_nobody() {
    let st = stand_with("scim_groups_narrow", "scim/groups_narrow_setup.yaml");
    let ada = st.person("ada@example.test", "employee");
    let frozen_joiner = st.person_named("ice@example.test", "employee", "frozen");
    let frozen_member = st.person_named("snow@example.test", "engineer", "frozen");
    let grace = st.person("grace@example.test", "engineer");

    // Joining: Ada would be moved, the frozen person cannot be.
    let (status, refused) = st.patch(
        "engineer",
        json!([{ "op": "add", "path": "members", "value": [{ "value": ada }, { "value": frozen_joiner }] }]),
    );
    assert_eq!(status, 403, "{refused}");
    assert_eq!(
        refused,
        json!({
            "schemas": [ERROR],
            "status": "403",
            "detail": format!("this role may not put the person with id {frozen_joiner} in the group; nothing was changed")
        })
    );
    assert_eq!(st.role(&ada).as_deref(), Some("employee"));
    assert_eq!(st.role(&frozen_joiner).as_deref(), Some("employee"));

    // Leaving: the frozen member stays in the group, so the provider is told.
    let (status, refused) = st.patch(
        "engineer",
        json!([{ "op": "remove", "path": format!("members[value eq \"{frozen_member}\"]") }]),
    );
    assert_eq!(status, 403, "{refused}");
    assert_eq!(
        refused["detail"],
        json!(format!(
            "this role may not take the person with id {frozen_member} out of the group; nothing was changed"
        ))
    );
    assert_eq!(st.role(&frozen_member).as_deref(), Some("engineer"));

    // A replacement that would move Ada in and the frozen member out: neither.
    let (status, _) = st.scim(
        "PUT",
        "/Groups/engineer",
        Some(json!({ "displayName": "Engineering", "members": [{ "value": ada }, { "value": grace }] })),
    );
    assert_eq!(status, 403);
    assert_eq!(st.role(&ada).as_deref(), Some("employee"));
    assert_eq!(st.role(&frozen_member).as_deref(), Some("engineer"));

    // What the update permission covers still goes through.
    let (status, _) = st.patch(
        "engineer",
        json!([{ "op": "add", "path": "members", "value": [{ "value": ada }] }]),
    );
    assert_eq!(status, 200);
    assert_eq!(st.role(&ada).as_deref(), Some("engineer"));
}
