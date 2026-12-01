//! SCIM 2.0 over the people this deployment keeps (`/scim/v2`, ADR
//! api-surfaces/032, RFC 7643 and RFC 7644).
//!
//! A translation, not an authority. Every request is answered for one role —
//! the role `scim.yaml` names, the role of the identity provider's access
//! key — and every read or write is one GraphQL operation on the tracked
//! `donat.auth_user`, run through the same pipeline as any request under the
//! caller's verified session. Which columns the provider reads and writes,
//! which rows it reaches and its tenant are that role's permissions; nothing
//! here decides access. Every value a request carries reaches GraphQL as a
//! variable, never as text in the operation.
//!
//! What is served: Users (list with `userName eq` / `id eq`, get, create,
//! replace, patch, delete), the Groups `scim.yaml` declares (list with
//! `displayName eq` / `id eq` / `members eq`, get, membership by PATCH and
//! PUT, each change kept whole or not at all; ADR
//! api-surfaces/035) and the three discovery documents. Not served: creating
//! or deleting a group, bulk, sorting, ETags, passwords —
//! `ServiceProviderConfig` says so.
//!
//! A group is a declared role, and a member is a person whose `user_role` is
//! that role. Joining sets it, leaving sets `default_role`: one GraphQL
//! update under the provider's session, so its permissions decide whom a
//! group change may reach and which role it may give.

use std::collections::BTreeSet;

use axum::body::Bytes;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use donat_metadata::TableEntry;
use donat_metadata::scim::{ScimGroup, ScimMetadata, USERS_SCHEMA, USERS_TABLE, users_table};
use donat_schema::{Session, column_graphql_name, crud_roots, root_names, table_base_name};
use serde_json::{Map as JsonMap, Value as Json, json};

use crate::state::SharedState;

const PREFIX: &str = "/scim/v2";
const CONTENT_TYPE: &str = "application/scim+json";
const USER_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:User";
const LIST_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:ListResponse";
const ERROR_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:Error";
const PATCH_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:PatchOp";
const GROUP_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";
/// What `ServiceProviderConfig` says about groups, which RFC 7643 has no
/// attribute for: that they are declared, never created or deleted here.
const GROUPS_EXTENSION: &str = "urn:donat:params:scim:schemas:extension:2.0:ServiceProviderConfig";
/// How many people one page holds when the provider names no `count`, and
/// the most it may name.
const DEFAULT_COUNT: i64 = 100;
const MAX_COUNT: i64 = 200;
/// The most members one Group answer (or one page of them) lists. Past it
/// the provider is told to read without members, never given a short list.
const MAX_MEMBERS: usize = 10_000;

/// A SCIM error: the status, an optional `scimType`, and a sentence.
#[derive(Debug, PartialEq)]
struct ScimError {
    status: StatusCode,
    scim_type: Option<&'static str>,
    detail: String,
}

impl ScimError {
    fn new(status: StatusCode, scim_type: Option<&'static str>, detail: impl Into<String>) -> Self {
        Self {
            status,
            scim_type,
            detail: detail.into(),
        }
    }
    fn bad(scim_type: &'static str, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, Some(scim_type), detail)
    }
    fn not_found(id: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            None,
            format!("no person with id {id}"),
        )
    }
}

fn scim_json(status: StatusCode, body: &Json) -> Response {
    let mut response = (status, body.to_string()).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(CONTENT_TYPE));
    response
}

impl IntoResponse for ScimError {
    fn into_response(self) -> Response {
        let mut body = json!({
            "schemas": [ERROR_SCHEMA],
            "status": self.status.as_u16().to_string(),
            "detail": self.detail,
        });
        if let Some(scim_type) = self.scim_type {
            body["scimType"] = json!(scim_type);
        }
        scim_json(self.status, &body)
    }
}

/// Every `/scim/v2/...` request.
pub async fn dispatch(
    State(state): State<SharedState>,
    method: Method,
    uri: Uri,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    match answer(&state, &method, &uri, query.as_deref(), &headers, &body).await {
        Ok(response) => response,
        Err(error) => error.into_response(),
    }
}

async fn answer(
    state: &SharedState,
    method: &Method,
    uri: &Uri,
    query: Option<&str>,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Response, ScimError> {
    let engine = state.engine_snapshot().await;
    // Without `scim.yaml` there is no SCIM here at all.
    let Some(scim) = engine.metadata.scim.clone() else {
        return Err(ScimError::new(
            StatusCode::NOT_FOUND,
            None,
            "SCIM is not served here",
        ));
    };
    let path = uri
        .path()
        .strip_prefix(PREFIX)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    // The discovery documents say what is served, to anybody: they hold
    // nothing about anybody.
    match (method.as_str(), path.as_str()) {
        ("GET", "/ServiceProviderConfig") => {
            return Ok(scim_json(StatusCode::OK, &service_provider_config(&scim)));
        }
        ("GET", "/ResourceTypes") => {
            return Ok(scim_json(StatusCode::OK, &resource_types(&scim)));
        }
        ("GET", "/Schemas") => return Ok(scim_json(StatusCode::OK, &schemas(&scim))),
        ("GET", _) => {
            let found = |list: Json, key: &str, wanted: &str| {
                list["Resources"]
                    .as_array()
                    .and_then(|resources| resources.iter().find(|r| r[key] == json!(wanted)))
                    .cloned()
            };
            let document = if let Some(name) = path.strip_prefix("/ResourceTypes/") {
                Some(found(resource_types(&scim), "id", name))
            } else {
                path.strip_prefix("/Schemas/")
                    .map(|urn| found(schemas(&scim), "id", urn))
            };
            match document {
                Some(Some(document)) => return Ok(scim_json(StatusCode::OK, &document)),
                Some(None) => {
                    return Err(ScimError::new(
                        StatusCode::NOT_FOUND,
                        None,
                        "no such SCIM endpoint",
                    ));
                }
                None => {}
            }
        }
        _ => {}
    }
    let session = match crate::gql::resolve_data_session(state, headers).await {
        Ok(session) => session,
        // Over the role's ceiling is not a bad credential: a provider told
        // 401 may stop provisioning altogether.
        Err((_, body)) if body.to_string().contains("rate-limit-exceeded") => {
            let mut response = ScimError::new(
                StatusCode::TOO_MANY_REQUESTS,
                None,
                "too many requests for this role; try again in a minute",
            )
            .into_response();
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
            return Ok(response);
        }
        Err(_) => {
            let mut response = ScimError::new(
                StatusCode::UNAUTHORIZED,
                None,
                "the request carries no verified session",
            )
            .into_response();
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            return Ok(response);
        }
    };
    if session.role != scim.role {
        return Err(ScimError::new(
            StatusCode::FORBIDDEN,
            None,
            format!("SCIM is answered to the role `{}` only", scim.role),
        ));
    }
    let Some((_, entry)) = users_table(&engine.metadata) else {
        return Err(ScimError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            None,
            format!("{USERS_SCHEMA}.{USERS_TABLE} is not tracked"),
        ));
    };
    let users = Users::of(entry, &scim);
    let call = Call {
        state,
        session: &session,
        headers,
    };
    // An id is a path segment, percent-encoded by the provider: a single
    // sign-on id such as `google-oauth2|123` arrives as `google-oauth2%7C123`.
    let decoded = |segment: &str| {
        percent_encoding::percent_decode_str(segment)
            .decode_utf8_lossy()
            .into_owned()
    };
    let id = path.strip_prefix("/Users/").map(decoded);
    // Groups are served only where `scim.yaml` declares some.
    let group_id = path
        .strip_prefix("/Groups/")
        .filter(|_| !scim.groups.is_empty())
        .map(decoded);
    let groups_path = path == "/Groups" && !scim.groups.is_empty();
    let started = crate::journal::CallStart::now();
    let operation = format!(
        "scim {} {}",
        method.as_str(),
        if id.is_some() {
            "/Users/{id}"
        } else if group_id.is_some() {
            "/Groups/{id}"
        } else {
            path.as_str()
        }
    );
    let result = match (method.as_str(), path.as_str(), id) {
        _ if groups_path || group_id.is_some() => {
            let groups = Groups {
                users: &users,
                scim: &scim,
            };
            match (method.as_str(), group_id) {
                ("GET", None) => groups.list(&call, query).await,
                ("GET", Some(id)) => groups
                    .get(&call, &id, &Params::parse(query.unwrap_or(""))?)
                    .await
                    .map(|group| scim_json(StatusCode::OK, &group)),
                ("PATCH", Some(id)) => {
                    let patch = parse_body(body)?;
                    groups.patch(&call, &id, &patch, query).await
                }
                ("PUT", Some(id)) => {
                    let group = parse_body(body)?;
                    groups.replace(&call, &id, &group, query).await
                }
                ("POST", None) | ("DELETE", Some(_)) => Err(ScimError::new(
                    StatusCode::FORBIDDEN,
                    None,
                    "groups are declared in scim.yaml: a provider changes who is in one, never which groups there are",
                )),
                _ => Err(ScimError::new(
                    StatusCode::NOT_FOUND,
                    None,
                    "no such SCIM endpoint",
                )),
            }
        }
        ("GET", "/Users", _) => users.list(&call, query).await,
        ("POST", "/Users", _) => {
            let user = parse_body(body)?;
            users
                .create(&call, &user, scim.default_role.as_deref())
                .await
        }
        ("GET", _, Some(id)) => users
            .get(&call, &id)
            .await
            .map(|user| scim_json(StatusCode::OK, &user)),
        ("PUT", _, Some(id)) => {
            let user = parse_body(body)?;
            users.replace(&call, &id, &user).await
        }
        ("PATCH", _, Some(id)) => {
            let patch = parse_body(body)?;
            users.patch(&call, &id, &patch).await
        }
        ("DELETE", _, Some(id)) => users.delete(&call, &id).await,
        _ => Err(ScimError::new(
            StatusCode::NOT_FOUND,
            None,
            "no such SCIM endpoint",
        )),
    };
    // One row in the journal per provisioning call, under the provider's
    // session, as a REST call: who created, changed or removed whom is what
    // an auditor reads first.
    let (status, refusal) = match &result {
        Ok(response) => (response.status(), None),
        Err(error) => (error.status, Some(json!({ "error": error.detail }))),
    };
    crate::journal::record_rest(
        state,
        &session,
        &started,
        headers,
        &operation,
        status,
        refusal.as_ref(),
    )
    .await;
    result
}

/// `value` as an `ilike` pattern that matches only itself.
fn like_literal(value: &str) -> String {
    let mut pattern = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern
}

/// Creations and re-addressings of one address take turns on this replica:
/// the check that the address is free and the write that takes it are two
/// operations. (Two replicas can still race; the provider's own retry then
/// finds the row.)
async fn address_turn(email: &str) -> tokio::sync::OwnedMutexGuard<()> {
    static TURNS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    > = std::sync::OnceLock::new();
    let lock = {
        let mut turns = TURNS
            .get_or_init(Default::default)
            .lock()
            .expect("the turns are not poisoned");
        turns.retain(|_, lock| std::sync::Arc::strong_count(lock) > 1);
        turns.entry(email.to_string()).or_default().clone()
    };
    lock.lock_owned().await
}

/// What a path segment cannot hold as itself.
const SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// A user id as a path segment.
fn encoded(id: &str) -> String {
    percent_encoding::utf8_percent_encode(id, SEGMENT).to_string()
}

fn parse_body(body: &[u8]) -> Result<Json, ScimError> {
    let value: Json = serde_json::from_slice(body).map_err(|error| {
        ScimError::bad("invalidSyntax", format!("the body is not JSON: {error}"))
    })?;
    if !value.is_object() {
        return Err(ScimError::bad(
            "invalidSyntax",
            "the body must be an object",
        ));
    }
    Ok(value)
}

/// One request's way into GraphQL.
struct Call<'a> {
    state: &'a SharedState,
    session: &'a Session,
    headers: &'a HeaderMap,
}

impl Call<'_> {
    /// Run `query` with `variables` as the caller; the `data`, or the
    /// refusal as a SCIM error.
    async fn run(&self, query: &str, variables: Json) -> Result<Json, ScimError> {
        let body = json!({ "query": query, "variables": variables });
        let (_, response) =
            crate::gql::execute_full(self.state, self.session, &body, false, self.headers).await;
        if let Some(error) = response
            .get("errors")
            .and_then(Json::as_array)
            .and_then(|errors| errors.first())
        {
            return Err(graphql_error(error));
        }
        Ok(response.get("data").cloned().unwrap_or(Json::Null))
    }

    /// Run the mutation `query` as the caller inside a transaction held
    /// here, and keep what it wrote only if `keep` accepts the `data` it
    /// returned: a change the permissions let through for some people and
    /// not for others is rolled back whole. Planned and run exactly as a
    /// request is (the same planner, permissions and SQL), only committed
    /// by this caller.
    async fn run_kept(
        &self,
        query: &str,
        variables: Json,
        keep: impl FnOnce(&Json) -> Result<(), ScimError>,
    ) -> Result<Json, ScimError> {
        use crate::gql::{PlannedOperation, PostgresMutation};
        let unexpected =
            |detail: &str| ScimError::new(StatusCode::INTERNAL_SERVER_ERROR, None, detail);
        let refused = |body: &Json| match body
            .get("errors")
            .and_then(Json::as_array)
            .and_then(|errors| errors.first())
        {
            Some(error) => graphql_error(error),
            None => unexpected("the change was refused"),
        };
        let document = graphql_parser::parse_query::<String>(query)
            .map_err(|_| unexpected("the change could not be planned"))?
            .into_static();
        let variables = match variables {
            Json::Object(variables) => variables,
            _ => JsonMap::new(),
        };
        let (engine, plan) = match crate::gql::plan_operation(
            self.state,
            self.session,
            false,
            &document,
            &variables,
            None,
        )
        .await
        {
            PlannedOperation::Planned { engine, plan } => (engine, plan),
            PlannedOperation::Answered(body) => return Err(refused(&body)),
            _ => return Err(unexpected("the change is not a write to the users table")),
        };
        let donat_schema::MultiSourcePlan::Mutation {
            source: Some(source),
            roots,
            response,
        } = plan
        else {
            return Err(unexpected("the change is not a write to the users table"));
        };
        let Some(crate::state::SourceRuntime::Postgres { pool, .. }) =
            engine.runtimes.get(&source).cloned()
        else {
            return Err(unexpected("the users table is not in a Postgres source"));
        };
        let mutation = PostgresMutation::render(&roots, self.state.stringify_numerics);
        drop(engine);
        let mut client = pool
            .get()
            .await
            .map_err(|error| unexpected(&format!("connection pool error: {error}")))?;
        let tx = client
            .transaction()
            .await
            .map_err(|error| refused(&mutation.transaction_error_json(&error)))?;
        let data = match crate::gql::run_postgres_mutation(&tx, &mutation).await {
            Ok(data) => crate::gql::assemble_multi_source_response(&response, [Json::Object(data)]),
            Err(body) => {
                let _ = tx.rollback().await;
                return Err(refused(&body));
            }
        };
        if let Err(error) = keep(&data) {
            if let Err(rollback) = tx.rollback().await {
                tracing::warn!(target: "donat::scim", %rollback, "rolling back a refused change");
            }
            return Err(error);
        }
        tx.commit()
            .await
            .map_err(|error| refused(&mutation.transaction_error_json(&error)))?;
        Ok(data)
    }

    /// This replica just changed these people's rows: what it remembered
    /// about them goes, so a role change or a block bites on their next
    /// request rather than after the few seconds a standing is reused for.
    fn changed(&self, ids: &[String]) {
        if let Some(auth) = &self.state.auth {
            for id in ids {
                auth.row_changed(id);
            }
        }
    }
}

/// What a GraphQL refusal is to a SCIM client.
fn graphql_error(error: &Json) -> ScimError {
    let message = error
        .get("message")
        .and_then(Json::as_str)
        .unwrap_or("the request was refused")
        .to_string();
    match error
        .pointer("/extensions/code")
        .and_then(Json::as_str)
        .unwrap_or_default()
    {
        // A unique key is a conflict; any other constraint is a value the
        // database refuses.
        "constraint-violation" if message.to_ascii_lowercase().contains("unique") => {
            ScimError::new(StatusCode::CONFLICT, Some("uniqueness"), message)
        }
        "constraint-violation" => ScimError::bad("invalidValue", message),
        "permission-error" | "validation-failed" | "access-denied" => ScimError::new(
            StatusCode::FORBIDDEN,
            None,
            format!("this role may not do that: {message}"),
        ),
        "data-exception" | "bad-request" => ScimError::bad("invalidValue", message),
        _ => ScimError::new(StatusCode::INTERNAL_SERVER_ERROR, None, message),
    }
}

/// The GraphQL names of `donat.auth_user` as this deployment spells them.
struct Users {
    select: String,
    by_pk: String,
    aggregate: String,
    insert: String,
    update: String,
    delete: String,
    bool_exp: String,
    insert_input: String,
    set_input: String,
    id: String,
    email: String,
    alias: String,
    role: String,
    blocked: String,
    created: String,
    updated: String,
    /// The declared groups, for a User's read-only `groups`.
    groups: Vec<ScimGroup>,
}

impl Users {
    fn of(entry: &TableEntry, scim: &ScimMetadata) -> Self {
        let roots = root_names(entry);
        let crud = crud_roots(entry);
        let base = table_base_name(entry);
        let column = |name: &str| column_graphql_name(entry, name);
        Self {
            select: crud.query,
            by_pk: roots.select_by_pk,
            aggregate: roots.select_aggregate,
            insert: crud.insert,
            update: crud.update,
            delete: crud.delete,
            bool_exp: format!("{base}_bool_exp"),
            insert_input: format!("{base}_insert_input"),
            set_input: format!("{base}_set_input"),
            id: column("user_id"),
            email: column("user_email"),
            alias: column("user_alias"),
            role: column("user_role"),
            blocked: column("blocked"),
            created: column("created_at"),
            updated: column("updated_at"),
            groups: scim.groups.clone(),
        }
    }

    fn fields(&self) -> String {
        format!(
            "{} {} {} {} {} {} {}",
            self.id, self.email, self.alias, self.role, self.blocked, self.created, self.updated
        )
    }

    /// A row as a SCIM User.
    fn user(&self, row: &Json) -> Json {
        let text = |name: &str| row.get(name).and_then(Json::as_str).map(str::to_string);
        let id = text(&self.id).unwrap_or_default();
        let email = text(&self.email);
        let alias = text(&self.alias);
        let mut user = json!({
            "schemas": [USER_SCHEMA],
            "id": id,
            "userName": email,
            "active": !row.get(&self.blocked).and_then(Json::as_bool).unwrap_or(false),
            "meta": {
                "resourceType": "User",
                "created": text(&self.created),
                "lastModified": text(&self.updated).or_else(|| text(&self.created)),
                "location": format!("{PREFIX}/Users/{}", encoded(&id)),
            },
        });
        if let Some(email) = email {
            user["emails"] = json!([{ "value": email, "primary": true, "type": "work" }]);
        }
        if let Some(alias) = alias {
            user["displayName"] = json!(alias);
            user["name"] = json!({ "formatted": alias });
        }
        if let Some(role) = text(&self.role) {
            // The one declared group the role is, if it is one.
            if let Some(group) = self.groups.iter().find(|group| group.role == role) {
                user["groups"] = json!([{
                    "value": group.role,
                    "display": group.name,
                    "$ref": format!("{PREFIX}/Groups/{}", encoded(&group.role)),
                    "type": "direct",
                }]);
            }
            user["roles"] = json!([{ "value": role, "primary": true }]);
        }
        user
    }

    async fn list(&self, call: &Call<'_>, query: Option<&str>) -> Result<Response, ScimError> {
        let params = Params::parse(query.unwrap_or(""))?;
        let filter = match &params.filter {
            None => json!({}),
            Some(filter) => self.filter(filter)?,
        };
        let operation = format!(
            "query ScimUsers($where: {bool_exp}!, $limit: Int!, $offset: Int!) {{ \
               users: {select}(where: $where, limit: $limit, offset: $offset, order_by: [{{{created}: asc}}, {{{id}: asc}}]) {{ {fields} }} \
               total: {aggregate}(where: $where) {{ aggregate {{ count }} }} }}",
            bool_exp = self.bool_exp,
            select = self.select,
            created = self.created,
            id = self.id,
            fields = self.fields(),
            aggregate = self.aggregate,
        );
        let data = call
            .run(
                &operation,
                json!({ "where": filter, "limit": params.count, "offset": params.start_index - 1 }),
            )
            .await?;
        let resources: Vec<Json> = data["users"]
            .as_array()
            .map(|rows| rows.iter().map(|row| self.user(row)).collect())
            .unwrap_or_default();
        let total = data
            .pointer("/total/aggregate/count")
            .and_then(Json::as_i64)
            .unwrap_or(0);
        Ok(scim_json(
            StatusCode::OK,
            &json!({
                "schemas": [LIST_SCHEMA],
                "totalResults": total,
                "startIndex": params.start_index,
                "itemsPerPage": resources.len(),
                "Resources": resources,
            }),
        ))
    }

    /// `userName eq "…"` or `id eq "…"`, as a GraphQL `where`.
    fn filter(&self, filter: &str) -> Result<Json, ScimError> {
        let (attribute, value) = parse_filter(filter, USER_FILTERS)?;
        Ok(match attribute.as_str() {
            "username" => json!({ &self.email: { "_ilike": like_literal(&value) } }),
            "id" => json!({ &self.id: { "_eq": value } }),
            _ => {
                return Err(ScimError::bad(
                    "invalidFilter",
                    "only `userName eq` and `id eq` filters are served",
                ));
            }
        })
    }

    async fn get(&self, call: &Call<'_>, id: &str) -> Result<Json, ScimError> {
        let operation = format!(
            "query ScimUser($id: String!) {{ user: {by_pk}({pk}: $id) {{ {fields} }} }}",
            by_pk = self.by_pk,
            pk = self.id,
            fields = self.fields(),
        );
        let data = call.run(&operation, json!({ "id": id })).await?;
        match data.get("user") {
            Some(row) if row.is_object() => Ok(self.user(row)),
            _ => Err(ScimError::not_found(id)),
        }
    }

    /// The id of the person `email` names, other than `except`, when there is one.
    async fn holder(
        &self,
        call: &Call<'_>,
        email: &str,
        except: Option<&str>,
    ) -> Result<Option<String>, ScimError> {
        let operation = format!(
            "query ScimHolder($where: {bool_exp}!) {{ users: {select}(where: $where, limit: 1) {{ {id} }} }}",
            bool_exp = self.bool_exp,
            select = self.select,
            id = self.id,
        );
        // Whatever case a row was written in: the operator's own writes are
        // not lower-cased by anything.
        let mut filter = json!({ &self.email: { "_ilike": like_literal(email) } });
        if let Some(except) = except {
            filter[&self.id] = json!({ "_neq": except });
        }
        let data = call.run(&operation, json!({ "where": filter })).await?;
        Ok(data["users"]
            .as_array()
            .and_then(|rows| rows.first())
            .and_then(|row| row.get(&self.id))
            .and_then(Json::as_str)
            .map(str::to_string))
    }

    async fn create(
        &self,
        call: &Call<'_>,
        body: &Json,
        default_role: Option<&str>,
    ) -> Result<Response, ScimError> {
        let person = Person::from_resource(body)?;
        let email = person
            .email
            .clone()
            .ok_or_else(|| ScimError::bad("invalidValue", "userName is required"))?;
        let _turn = address_turn(&email).await;
        if self.holder(call, &email, None).await?.is_some() {
            return Err(ScimError::new(
                StatusCode::CONFLICT,
                Some("uniqueness"),
                format!("a person with userName {email} exists"),
            ));
        }
        // Only what the provider said, and the role it is given: a column
        // left at its default needs no permission to stay there.
        let mut object = JsonMap::new();
        object.insert(self.email.clone(), json!(email));
        if let Some(Some(alias)) = &person.alias {
            object.insert(self.alias.clone(), json!(alias));
        }
        if person.active == Some(false) {
            object.insert(self.blocked.clone(), json!(true));
        }
        if let Some(role) = default_role {
            object.insert(self.role.clone(), json!(role));
        }
        let operation = format!(
            "mutation ScimCreate($objects: [{input}!]!) {{ created: {insert}(objects: $objects) {{ returning {{ {fields} }} }} }}",
            input = self.insert_input,
            insert = self.insert,
            fields = self.fields(),
        );
        let data = call.run(&operation, json!({ "objects": [object] })).await?;
        let row = data
            .pointer("/created/returning/0")
            .cloned()
            .ok_or_else(|| {
                ScimError::new(StatusCode::FORBIDDEN, None, "the person was not created")
            })?;
        let user = self.user(&row);
        let mut response = scim_json(StatusCode::CREATED, &user);
        if let Ok(location) =
            HeaderValue::from_str(user["meta"]["location"].as_str().unwrap_or_default())
        {
            response.headers_mut().insert(header::LOCATION, location);
        }
        Ok(response)
    }

    async fn replace(&self, call: &Call<'_>, id: &str, body: &Json) -> Result<Response, ScimError> {
        let person = Person::from_resource(body)?;
        let email = person
            .email
            .clone()
            .ok_or_else(|| ScimError::bad("invalidValue", "userName is required"))?;
        // A replacement says everything: what it leaves out is cleared.
        let set = Person {
            email: Some(email),
            alias: Some(person.alias.clone().flatten()),
            // Left out, `active` is left as it is: a replacement that forgets
            // it must not unblock somebody.
            active: person.active,
        };
        self.change(call, id, &set).await
    }

    async fn patch(&self, call: &Call<'_>, id: &str, body: &Json) -> Result<Response, ScimError> {
        let person = Person::from_patch(body)?;
        if person.is_empty() {
            // Nothing this server keeps was changed: the person as they are.
            return self
                .get(call, id)
                .await
                .map(|user| scim_json(StatusCode::OK, &user));
        }
        self.change(call, id, &person).await
    }

    /// Set what `person` says on the row `id`.
    async fn change(
        &self,
        call: &Call<'_>,
        id: &str,
        person: &Person,
    ) -> Result<Response, ScimError> {
        let _turn = match &person.email {
            Some(email) => Some(address_turn(email).await),
            None => None,
        };
        if let Some(email) = &person.email
            && self.holder(call, email, Some(id)).await?.is_some()
        {
            return Err(ScimError::new(
                StatusCode::CONFLICT,
                Some("uniqueness"),
                format!("a person with userName {email} exists"),
            ));
        }
        let mut set = JsonMap::new();
        if let Some(email) = &person.email {
            set.insert(self.email.clone(), json!(email));
        }
        if let Some(alias) = &person.alias {
            set.insert(self.alias.clone(), json!(alias));
        }
        if let Some(active) = person.active {
            set.insert(self.blocked.clone(), json!(!active));
        }
        let operation = format!(
            "mutation ScimChange($id: String!, $set: {set_input}!) {{ changed: {update}(where: {{{pk}: {{_eq: $id}}}}, _set: $set) {{ returning {{ {fields} }} }} }}",
            set_input = self.set_input,
            update = self.update,
            pk = self.id,
            fields = self.fields(),
        );
        let data = call
            .run(&operation, json!({ "id": id, "set": set }))
            .await?;
        match data.pointer("/changed/returning/0") {
            Some(row) => {
                call.changed(&[id.to_string()]);
                Ok(scim_json(StatusCode::OK, &self.user(row)))
            }
            None => Err(ScimError::not_found(id)),
        }
    }

    async fn delete(&self, call: &Call<'_>, id: &str) -> Result<Response, ScimError> {
        let operation = format!(
            "mutation ScimDelete($id: String!) {{ deleted: {delete}(where: {{{pk}: {{_eq: $id}}}}) {{ affected_rows }} }}",
            delete = self.delete,
            pk = self.id,
        );
        let data = call.run(&operation, json!({ "id": id })).await?;
        match data
            .pointer("/deleted/affected_rows")
            .and_then(Json::as_i64)
        {
            Some(n) if n > 0 => Ok(StatusCode::NO_CONTENT.into_response()),
            _ => Err(ScimError::not_found(id)),
        }
    }
}

/// The groups `scim.yaml` declares, read and changed through the users
/// table: a group is a role, a member is a person who has it.
struct Groups<'a> {
    users: &'a Users,
    scim: &'a ScimMetadata,
}

/// One thing a PATCH or PUT does to a group's members, applied in order.
#[derive(Debug, PartialEq)]
enum Change {
    Add(Vec<String>),
    Remove(Vec<String>),
    RemoveAll,
    Replace(Vec<String>),
}

impl Groups<'_> {
    fn declared(&self, id: &str) -> Result<&ScimGroup, ScimError> {
        self.scim
            .groups
            .iter()
            .find(|group| group.role == id)
            .ok_or_else(|| {
                ScimError::new(
                    StatusCode::NOT_FOUND,
                    None,
                    format!("no group with id {id}"),
                )
            })
    }

    /// A declared group as a SCIM Group, with the members among `rows` when
    /// they were asked for.
    fn group(&self, group: &ScimGroup, rows: Option<&[Json]>) -> Json {
        let users = self.users;
        let mut body = json!({
            "schemas": [GROUP_SCHEMA],
            "id": group.role,
            "displayName": group.name,
            "meta": {
                "resourceType": "Group",
                "location": format!("{PREFIX}/Groups/{}", encoded(&group.role)),
            },
        });
        if let Some(rows) = rows {
            let members: Vec<Json> = rows
                .iter()
                .filter(|row| row.get(&users.role).and_then(Json::as_str) == Some(&group.role))
                .map(|row| {
                    let id = row
                        .get(&users.id)
                        .and_then(Json::as_str)
                        .unwrap_or_default();
                    json!({
                        "value": id,
                        "display": row.get(&users.email),
                        "$ref": format!("{PREFIX}/Users/{}", encoded(id)),
                        "type": "User",
                    })
                })
                .collect();
            body["members"] = json!(members);
        }
        body
    }

    /// The people whose role is one of `roles`, as the provider may see
    /// them: id, address and role.
    async fn members(&self, call: &Call<'_>, roles: &[&str]) -> Result<Vec<Json>, ScimError> {
        let users = self.users;
        let operation = format!(
            "query ScimMembers($where: {bool_exp}!, $limit: Int!) {{ \
               users: {select}(where: $where, limit: $limit, order_by: [{{{created}: asc}}, {{{id}: asc}}]) {{ {id} {email} {role} }} }}",
            bool_exp = users.bool_exp,
            select = users.select,
            created = users.created,
            id = users.id,
            email = users.email,
            role = users.role,
        );
        let data = call
            .run(
                &operation,
                json!({ "where": { &users.role: { "_in": roles } }, "limit": MAX_MEMBERS + 1 }),
            )
            .await?;
        let rows = data["users"].as_array().cloned().unwrap_or_default();
        // Never a list cut short in silence: a replacement computed from it
        // would leave whoever is past the cut in the group.
        if rows.len() > MAX_MEMBERS {
            return Err(ScimError::bad(
                "tooMany",
                format!(
                    "more than {MAX_MEMBERS} members; read the group with excludedAttributes=members, and change it by add and remove"
                ),
            ));
        }
        Ok(rows)
    }

    /// The role of the person `id`, as the provider may see them: what a
    /// `members eq` filter asks about.
    async fn role_of(&self, call: &Call<'_>, id: &str) -> Result<Option<String>, ScimError> {
        let users = self.users;
        let operation = format!(
            "query ScimMemberRole($where: {bool_exp}!) {{ users: {select}(where: $where, limit: 1) {{ {role} }} }}",
            bool_exp = users.bool_exp,
            select = users.select,
            role = users.role,
        );
        let data = call
            .run(&operation, json!({ "where": { &users.id: { "_eq": id } } }))
            .await?;
        Ok(data
            .pointer("/users/0")
            .and_then(|row| row.get(&users.role))
            .and_then(Json::as_str)
            .map(str::to_string))
    }

    async fn list(&self, call: &Call<'_>, query: Option<&str>) -> Result<Response, ScimError> {
        let params = Params::parse(query.unwrap_or(""))?;
        let mut matching: Vec<&ScimGroup> = self.scim.groups.iter().collect();
        // Equalities joined by `and`: Entra ID asks whether somebody is in a
        // group with `id eq "…" and members eq "…"`.
        for (attribute, value) in params
            .filter
            .as_deref()
            .map(|filter| parse_conjunction(filter, GROUP_FILTERS))
            .transpose()?
            .unwrap_or_default()
        {
            match attribute.as_str() {
                // A display name is not case-exact (RFC 7643).
                "displayname" => {
                    matching.retain(|group| group.name.trim().eq_ignore_ascii_case(value.trim()))
                }
                "id" => matching.retain(|group| group.role == value),
                "members" | "members.value" => {
                    let role = self.role_of(call, &value).await?;
                    matching.retain(|group| role.as_deref() == Some(group.role.as_str()));
                }
                _ => return Err(ScimError::bad("invalidFilter", GROUP_FILTERS)),
            }
        }
        let total = matching.len();
        let page: Vec<&ScimGroup> = matching
            .into_iter()
            .skip(usize::try_from(params.start_index - 1).unwrap_or(0))
            .take(usize::try_from(params.count).unwrap_or(0))
            .collect();
        let rows = if params.members && !page.is_empty() {
            let roles: Vec<&str> = page.iter().map(|group| group.role.as_str()).collect();
            Some(self.members(call, &roles).await?)
        } else {
            None
        };
        let resources: Vec<Json> = page
            .iter()
            .map(|group| self.group(group, rows.as_deref()))
            .collect();
        Ok(scim_json(
            StatusCode::OK,
            &json!({
                "schemas": [LIST_SCHEMA],
                "totalResults": total,
                "startIndex": params.start_index,
                "itemsPerPage": resources.len(),
                "Resources": resources,
            }),
        ))
    }

    async fn get(&self, call: &Call<'_>, id: &str, params: &Params) -> Result<Json, ScimError> {
        let group = self.declared(id)?;
        let rows = if params.members {
            Some(self.members(call, &[&group.role]).await?)
        } else {
            None
        };
        Ok(self.group(group, rows.as_deref()))
    }

    async fn patch(
        &self,
        call: &Call<'_>,
        id: &str,
        body: &Json,
        query: Option<&str>,
    ) -> Result<Response, ScimError> {
        let group = self.declared(id)?;
        let changes = membership_changes(body, group)?;
        self.apply(call, group, &changes, query).await
    }

    /// A whole Group, as PUT sends it. Left out, `members` is left as it
    /// is: a replacement that forgets them must not demote everybody.
    async fn replace(
        &self,
        call: &Call<'_>,
        id: &str,
        body: &Json,
        query: Option<&str>,
    ) -> Result<Response, ScimError> {
        let group = self.declared(id)?;
        same_name(group, body.get("displayName"))?;
        let changes = match body.get("members") {
            None => Vec::new(),
            Some(members) => vec![Change::Replace(member_ids(members)?)],
        };
        self.apply(call, group, &changes, query).await
    }

    /// Who is in `group` after `changes`, written as one GraphQL mutation:
    /// those who join are given its role, those who leave the default role.
    async fn apply(
        &self,
        call: &Call<'_>,
        group: &ScimGroup,
        changes: &[Change],
        query: Option<&str>,
    ) -> Result<Response, ScimError> {
        let params = Params::parse(query.unwrap_or(""))?;
        let users = self.users;
        let current: BTreeSet<String> = self
            .members(call, &[&group.role])
            .await?
            .iter()
            .filter_map(|row| row.get(&users.id).and_then(Json::as_str))
            .map(str::to_string)
            .collect();
        let mut wanted = current.clone();
        for change in changes {
            match change {
                Change::Add(ids) => wanted.extend(ids.iter().cloned()),
                Change::Remove(ids) => {
                    for id in ids {
                        wanted.remove(id);
                    }
                }
                Change::RemoveAll => wanted.clear(),
                Change::Replace(ids) => wanted = ids.iter().cloned().collect(),
            }
        }
        let joining: Vec<String> = wanted.difference(&current).cloned().collect();
        let leaving: Vec<String> = current.difference(&wanted).cloned().collect();
        if !joining.is_empty() {
            // Only somebody this role may see can join, and nothing is
            // written when one of them cannot.
            let operation = format!(
                "query ScimVisible($where: {bool_exp}!) {{ users: {select}(where: $where) {{ {id} }} }}",
                bool_exp = users.bool_exp,
                select = users.select,
                id = users.id,
            );
            let data = call
                .run(
                    &operation,
                    json!({ "where": { &users.id: { "_in": joining } } }),
                )
                .await?;
            let visible: BTreeSet<&str> = data["users"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| row.get(&users.id).and_then(Json::as_str))
                .collect();
            if let Some(missing) = joining.iter().find(|id| !visible.contains(id.as_str())) {
                return Err(ScimError::bad(
                    "invalidValue",
                    format!("no person with id {missing} that this role may change"),
                ));
            }
        }
        if !joining.is_empty() || !leaving.is_empty() {
            let changed = self.write(call, group, &joining, &leaving).await?;
            call.changed(&changed);
        }
        let rows = if params.members {
            Some(self.members(call, &[&group.role]).await?)
        } else {
            None
        };
        Ok(scim_json(
            StatusCode::OK,
            &self.group(group, rows.as_deref()),
        ))
    }

    /// One mutation, one transaction: the update that gives `joining` the
    /// group's role, and the one that gives `leaving` the default role (or
    /// none). Kept only if each update returns every person it was meant
    /// for: one the update permission's filter or check leaves out (a
    /// tenant, a session variable) refuses the whole change, so a provider
    /// is never told a removal happened that did not. The ids it changed.
    async fn write(
        &self,
        call: &Call<'_>,
        group: &ScimGroup,
        joining: &[String],
        leaving: &[String],
    ) -> Result<Vec<String>, ScimError> {
        let users = self.users;
        let mut parameters = Vec::new();
        let mut fields = Vec::new();
        let mut variables = JsonMap::new();
        let mut update = |name: &str, filter: Json, set: Json| {
            parameters.push(format!(
                "${name}Where: {}!, ${name}Set: {}!",
                users.bool_exp, users.set_input
            ));
            fields.push(format!(
                "{name}: {update}(where: ${name}Where, _set: ${name}Set) {{ returning {{ {id} }} }}",
                update = users.update,
                id = users.id,
            ));
            variables.insert(format!("{name}Where"), filter);
            variables.insert(format!("{name}Set"), set);
        };
        if !joining.is_empty() {
            update(
                "joined",
                json!({ &users.id: { "_in": joining } }),
                json!({ &users.role: group.role }),
            );
        }
        if !leaving.is_empty() {
            // Only somebody still in the group leaves it: a person moved
            // meanwhile keeps the role they were moved to.
            update(
                "left",
                json!({ "_and": [
                    { &users.id: { "_in": leaving } },
                    { &users.role: { "_eq": group.role } }
                ] }),
                json!({ &users.role: self.scim.default_role }),
            );
        }
        let operation = format!(
            "mutation ScimMembership({}) {{ {} }}",
            parameters.join(", "),
            fields.join(" ")
        );
        let returned = |data: &Json, name: &str| -> BTreeSet<String> {
            data.get(name)
                .and_then(|field| field.get("returning"))
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .filter_map(|row| row.get(&users.id).and_then(Json::as_str))
                .map(str::to_string)
                .collect()
        };
        let data = call
            .run_kept(&operation, Json::Object(variables), |data| {
                let joined = returned(data, "joined");
                if let Some(id) = joining.iter().find(|id| !joined.contains(*id)) {
                    return Err(ScimError::new(
                        StatusCode::FORBIDDEN,
                        None,
                        format!(
                            "this role may not put the person with id {id} in the group; nothing was changed"
                        ),
                    ));
                }
                let left = returned(data, "left");
                if let Some(id) = leaving.iter().find(|id| !left.contains(*id)) {
                    return Err(ScimError::new(
                        StatusCode::FORBIDDEN,
                        None,
                        format!(
                            "this role may not take the person with id {id} out of the group; nothing was changed"
                        ),
                    ));
                }
                Ok(())
            })
            .await?;
        Ok(returned(&data, "joined")
            .into_iter()
            .chain(returned(&data, "left"))
            .collect())
    }
}

/// What a path in a Group PatchOp names.
#[derive(Debug, PartialEq)]
enum GroupPath {
    Members,
    /// `members[value eq "<id>"]`: one member, as Entra ID removes one.
    Member(String),
    DisplayName,
    /// An attribute this server does not keep.
    Other,
}

fn group_path(path: &str) -> Result<GroupPath, ScimError> {
    let path = path.trim();
    let prefix = format!("{GROUP_SCHEMA}:");
    let path = match path.get(..prefix.len()) {
        Some(head) if head.eq_ignore_ascii_case(&prefix) => &path[prefix.len()..],
        _ => path,
    };
    let lower = path.to_ascii_lowercase();
    if lower == "members" {
        return Ok(GroupPath::Members);
    }
    if lower == "displayname" {
        return Ok(GroupPath::DisplayName);
    }
    if lower.starts_with("members[") {
        let invalid = || {
            ScimError::bad(
                "invalidPath",
                "a member is named by `members[value eq \"…\"]`",
            )
        };
        let inner = path["members[".len()..]
            .strip_suffix(']')
            .ok_or_else(invalid)?;
        let (attribute, id) = parse_filter(inner, "").map_err(|_| invalid())?;
        if attribute != "value" {
            return Err(invalid());
        }
        return Ok(GroupPath::Member(id));
    }
    Ok(GroupPath::Other)
}

/// The ids a `members` value names: `[{ "value": "<id>" }, …]`, as every
/// provider sends them; a bare id or a single object is read as one.
fn member_ids(value: &Json) -> Result<Vec<String>, ScimError> {
    let one = |item: &Json| -> Result<String, ScimError> {
        item.get("value")
            .unwrap_or(item)
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                ScimError::bad("invalidValue", "a member is `{ \"value\": \"<user id>\" }`")
            })
    };
    match value {
        Json::Array(items) => items.iter().map(one).collect(),
        Json::Null => Ok(Vec::new()),
        item => Ok(vec![one(item)?]),
    }
}

/// A group's name is the one `scim.yaml` gives it: a provider may repeat
/// it, whatever its case, and may not change it.
fn same_name(group: &ScimGroup, value: Option<&Json>) -> Result<(), ScimError> {
    match value {
        None | Some(Json::Null) => Ok(()),
        Some(Json::String(name)) if name.trim().eq_ignore_ascii_case(group.name.trim()) => Ok(()),
        Some(_) => Err(ScimError::bad(
            "mutability",
            format!(
                "the group `{}` is named in scim.yaml; its name is not changed over SCIM",
                group.name
            ),
        )),
    }
}

/// A Group PatchOp as membership changes: `add`, `remove` and `replace` of
/// `members`, with or without a path, as Entra ID, Okta and Google send
/// them. `displayName` may be repeated, never changed; anything else the
/// provider says about a group is not kept and is ignored.
fn membership_changes(body: &Json, group: &ScimGroup) -> Result<Vec<Change>, ScimError> {
    let operations = body
        .get("Operations")
        .and_then(Json::as_array)
        .ok_or_else(|| {
            ScimError::bad(
                "invalidSyntax",
                format!("a PATCH is a {PATCH_SCHEMA} with Operations"),
            )
        })?;
    let mut changes = Vec::new();
    for operation in operations {
        let op = operation
            .get("op")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let path = operation
            .get("path")
            .and_then(Json::as_str)
            .map(group_path)
            .transpose()?;
        let value = operation.get("value");
        match (op.as_str(), path) {
            ("add" | "replace", None) => {
                let Some(values) = value.and_then(Json::as_object) else {
                    return Err(ScimError::bad(
                        "invalidValue",
                        "an operation without a path takes an object",
                    ));
                };
                for (key, value) in values {
                    match group_path(key)? {
                        GroupPath::Members if op == "add" => {
                            changes.push(Change::Add(member_ids(value)?))
                        }
                        GroupPath::Members => changes.push(Change::Replace(member_ids(value)?)),
                        GroupPath::DisplayName => same_name(group, Some(value))?,
                        _ => {}
                    }
                }
            }
            ("add", Some(GroupPath::Members)) => {
                changes.push(Change::Add(member_ids(value.unwrap_or(&Json::Null))?))
            }
            ("replace", Some(GroupPath::Members)) => {
                changes.push(Change::Replace(member_ids(value.unwrap_or(&Json::Null))?))
            }
            ("remove", Some(GroupPath::Members)) => changes.push(match value {
                None | Some(Json::Null) => Change::RemoveAll,
                Some(value) => Change::Remove(member_ids(value)?),
            }),
            ("remove", Some(GroupPath::Member(id))) => changes.push(Change::Remove(vec![id])),
            ("add" | "replace", Some(GroupPath::Member(_))) => {
                return Err(ScimError::bad(
                    "invalidPath",
                    "a member is added by its value under `members`, not by a filtered path",
                ));
            }
            ("add" | "replace", Some(GroupPath::DisplayName)) => same_name(group, value)?,
            ("remove", Some(GroupPath::DisplayName)) => same_name(group, Some(&json!("")))?,
            ("add" | "replace" | "remove", Some(GroupPath::Other)) => {}
            _ => {
                return Err(ScimError::bad(
                    "invalidSyntax",
                    format!("operation `{op}` is not one of add, replace, remove"),
                ));
            }
        }
    }
    Ok(changes)
}

/// What a request says about a person, in this server's terms. `None` is
/// "not said"; `alias: Some(None)` is "cleared".
#[derive(Debug, Default, PartialEq)]
struct Person {
    email: Option<String>,
    alias: Option<Option<String>>,
    active: Option<bool>,
}

impl Person {
    fn is_empty(&self) -> bool {
        self.email.is_none() && self.alias.is_none() && self.active.is_none()
    }

    /// A whole User, as POST and PUT send it.
    fn from_resource(body: &Json) -> Result<Self, ScimError> {
        if body.get("password").is_some() {
            return Err(ScimError::bad(
                "invalidValue",
                "passwords are not set through SCIM: a person signs in by single sign-on or chooses a password at an invitation",
            ));
        }
        let mut person = Person::default();
        for (key, value) in body.as_object().into_iter().flatten() {
            person.take(key, value, false)?;
        }
        if person.email.is_none()
            && let Some(email) = primary_email(body)
        {
            person.email = Some(email);
        }
        Ok(person)
    }

    /// A PatchOp: `add` and `replace` of what this server keeps, with or
    /// without a path, and `remove` of the display name. Anything else a
    /// provider sends about a person this server does not keep is ignored, as
    /// the attributes it does not list in `/Schemas`.
    fn from_patch(body: &Json) -> Result<Self, ScimError> {
        let operations = body
            .get("Operations")
            .and_then(Json::as_array)
            .ok_or_else(|| {
                ScimError::bad(
                    "invalidSyntax",
                    format!("a PATCH is a {PATCH_SCHEMA} with Operations"),
                )
            })?;
        let mut person = Person::default();
        for operation in operations {
            let op = operation
                .get("op")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_ascii_lowercase();
            let path = operation.get("path").and_then(Json::as_str);
            let value = operation.get("value").unwrap_or(&Json::Null);
            match (op.as_str(), path) {
                ("add" | "replace", None) => {
                    let Some(values) = value.as_object() else {
                        return Err(ScimError::bad(
                            "invalidValue",
                            "an operation without a path takes an object",
                        ));
                    };
                    for (key, value) in values {
                        person.take(key, value, true)?;
                    }
                }
                ("add" | "replace", Some(path)) => person.take(path, value, true)?,
                ("remove", Some(path)) if is_alias_path(&unprefixed(path)) => {
                    person.alias = Some(None)
                }
                ("remove", Some(_)) => {}
                _ => {
                    return Err(ScimError::bad(
                        "invalidSyntax",
                        format!("operation `{op}` is not one of add, replace, remove"),
                    ));
                }
            }
        }
        Ok(person)
    }

    /// One attribute, by its SCIM name or path. Only `userName` changes the
    /// address in a PATCH: a provider that maps its users' mail to `emails`
    /// and their sign-in name to `userName` would otherwise re-address the
    /// row on every sync, and stop finding it by `userName`. A whole
    /// resource with no `userName` falls back to its primary email.
    fn take(&mut self, key: &str, value: &Json, patch: bool) -> Result<(), ScimError> {
        let lower = unprefixed(key);
        match lower.as_str() {
            "username" => self.email = Some(address(value)?),
            "active" => self.active = Some(boolean(value)?),
            "emails" if patch => {}
            "emails" => {
                if let Some(email) = primary_email(&json!({ "emails": value })) {
                    self.email.get_or_insert(email);
                }
            }
            "name" => {
                if let Some(name) = name_of(value) {
                    self.alias.get_or_insert(Some(name));
                }
            }
            "password" => {
                return Err(ScimError::bad(
                    "invalidValue",
                    "passwords are not set through SCIM",
                ));
            }
            _ if lower.starts_with("emails[") && lower.ends_with(".value") => {
                if !patch {
                    self.email.get_or_insert(address(value)?);
                }
            }
            _ if is_alias_path(&lower) => {
                self.alias = Some(match value {
                    Json::Null => None,
                    Json::String(alias) if alias.trim().is_empty() => None,
                    Json::String(alias) => Some(alias.trim().to_string()),
                    _ => {
                        return Err(ScimError::bad(
                            "invalidValue",
                            format!("{key} must be text"),
                        ));
                    }
                });
            }
            _ => {}
        }
        Ok(())
    }
}

/// A path without the core User schema's prefix, lower-cased:
/// `urn:ietf:params:scim:schemas:core:2.0:User:active` is `active`.
fn unprefixed(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    let prefix = format!("{}:", USER_SCHEMA.to_ascii_lowercase());
    lower
        .strip_prefix(&prefix)
        .map(str::to_string)
        .unwrap_or(lower)
}

/// A path without the core Group schema's prefix, lower-cased.
fn unprefixed_group(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    let prefix = format!("{}:", GROUP_SCHEMA.to_ascii_lowercase());
    lower
        .strip_prefix(&prefix)
        .map(str::to_string)
        .unwrap_or(lower)
}

fn is_alias_path(path: &str) -> bool {
    matches!(
        path.to_ascii_lowercase().as_str(),
        "displayname" | "name.formatted"
    )
}

/// A boolean, or the text of one: one provider sends `"False"`.
fn boolean(value: &Json) -> Result<bool, ScimError> {
    match value {
        Json::Bool(value) => Ok(*value),
        Json::String(text) if text.eq_ignore_ascii_case("true") => Ok(true),
        Json::String(text) if text.eq_ignore_ascii_case("false") => Ok(false),
        _ => Err(ScimError::bad(
            "invalidValue",
            "active must be true or false",
        )),
    }
}

/// An address, lower-cased: what a password login finds a row by.
fn address(value: &Json) -> Result<String, ScimError> {
    let text = value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| ScimError::bad("invalidValue", "userName must be text"))?;
    let lowered = text.to_lowercase();
    let (local, domain) = lowered
        .split_once('@')
        .ok_or_else(|| ScimError::bad("invalidValue", "userName must be an email address"))?;
    // The rule the table holds every address to: something, one `@`, and a
    // domain with a dot that has something on each side.
    let dotted = domain
        .char_indices()
        .any(|(at, ch)| ch == '.' && at > 0 && at + 1 < domain.len());
    if local.is_empty()
        || domain.contains('@')
        || !dotted
        || lowered.chars().any(char::is_whitespace)
    {
        return Err(ScimError::bad(
            "invalidValue",
            "userName must be an email address",
        ));
    }
    Ok(lowered)
}

/// The primary address of `emails`, or the first.
fn primary_email(body: &Json) -> Option<String> {
    let emails = body.get("emails")?.as_array()?;
    let chosen = emails
        .iter()
        .find(|email| email.get("primary").and_then(Json::as_bool) == Some(true))
        .or_else(|| emails.first())?;
    address(chosen.get("value")?).ok()
}

/// A display name from `name`: `formatted`, or the given and family names.
fn name_of(value: &Json) -> Option<String> {
    if let Some(formatted) = value.get("formatted").and_then(Json::as_str).map(str::trim)
        && !formatted.is_empty()
    {
        return Some(formatted.to_string());
    }
    let parts: Vec<&str> = ["givenName", "familyName"]
        .iter()
        .filter_map(|key| value.get(*key).and_then(Json::as_str).map(str::trim))
        .filter(|part| !part.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The list parameters: `filter`, `startIndex` (from 1), `count`.
#[derive(Debug, PartialEq)]
struct Params {
    filter: Option<String>,
    start_index: i64,
    count: i64,
    /// Whether a Group is answered with its members: not when the provider
    /// excludes them (`excludedAttributes=members`, as Entra ID asks), or
    /// names the attributes it wants and they are not among them.
    members: bool,
}

impl Params {
    fn parse(query: &str) -> Result<Self, ScimError> {
        let mut params = Params {
            filter: None,
            start_index: 1,
            count: DEFAULT_COUNT,
            members: true,
        };
        // `members`, or one of its sub-attributes (`members.value`).
        let names_members = |list: &str| {
            list.split(',').any(|name| {
                let name = unprefixed_group(name.trim());
                name == "members" || name.starts_with("members.")
            })
        };
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            match key.as_ref() {
                "filter" => params.filter = Some(value.into_owned()),
                "excludedAttributes" if names_members(&value) => params.members = false,
                "attributes" if !names_members(&value) => params.members = false,
                "startIndex" => {
                    params.start_index = value
                        .parse::<i64>()
                        .map_err(|_| ScimError::bad("invalidValue", "startIndex must be a number"))?
                        // GraphQL's Int is 32 bits.
                        .clamp(1, i64::from(i32::MAX));
                }
                "count" => {
                    params.count = value
                        .parse::<i64>()
                        .map_err(|_| ScimError::bad("invalidValue", "count must be a number"))?
                        .clamp(0, MAX_COUNT);
                }
                _ => {}
            }
        }
        Ok(params)
    }
}

/// The filters a list of Users is served with, and of Groups.
const USER_FILTERS: &str = "only `userName eq \"…\"` and `id eq \"…\"` are served";
const GROUP_FILTERS: &str = "only `displayName eq \"…\"`, `id eq \"…\"` and `members eq \"…\"`, alone or joined by `and`, are served";

/// Equalities joined by `and`, each as [`parse_filter`] reads one. An `and`
/// inside a quoted value is part of the value.
fn parse_conjunction(filter: &str, served: &str) -> Result<Vec<(String, String)>, ScimError> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    let bytes = filter.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if quoted {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => quoted = false,
                _ => {}
            }
        } else if byte == b'"' {
            quoted = true;
        } else if byte.is_ascii_whitespace()
            && filter
                .get(at + 1..at + 5)
                .is_some_and(|word| word.eq_ignore_ascii_case("and "))
        {
            parts.push(&filter[start..at]);
            at += 5;
            start = at;
            continue;
        }
        at += 1;
    }
    parts.push(&filter[start..]);
    parts
        .into_iter()
        .map(|part| parse_filter(part, served))
        .collect()
}

/// `<attribute> eq "<value>"`: the attribute lower-cased and the value.
/// Anything else is refused with `served`, the filters that are.
fn parse_filter(filter: &str, served: &str) -> Result<(String, String), ScimError> {
    let invalid = || ScimError::bad("invalidFilter", served);
    let filter = filter.trim();
    let (attribute, rest) = filter.split_once(char::is_whitespace).ok_or_else(invalid)?;
    let rest = rest.trim_start();
    let (operator, value) = rest.split_once(char::is_whitespace).ok_or_else(invalid)?;
    if !operator.eq_ignore_ascii_case("eq") {
        return Err(invalid());
    }
    let value: String = serde_json::from_str(value.trim()).map_err(|_| invalid())?;
    Ok((attribute.to_ascii_lowercase(), value))
}

fn service_provider_config(scim: &ScimMetadata) -> Json {
    // Groups' names and the roles they give are the deployment's
    // declaration, like everything else here: nothing about anybody.
    let declared: Vec<Json> = scim
        .groups
        .iter()
        .map(|group| json!({ "id": group.role, "displayName": group.name, "role": group.role }))
        .collect();
    json!({
        "schemas": [
            "urn:ietf:params:scim:schemas:core:2.0:ServiceProviderConfig",
            GROUPS_EXTENSION
        ],
        GROUPS_EXTENSION: {
            "groups": {
                "supported": !scim.groups.is_empty(),
                "create": false,
                "delete": false,
                "description": "Groups are declared in scim.yaml, each a role. A provider changes who is in one (PATCH, PUT); it never creates or deletes one. A person is in at most one: joining a group gives its role, leaving it gives the default role.",
                "declared": declared,
            }
        },
        "documentationUri": "https://donatlabs.github.io/donat/",
        "patch": { "supported": true },
        "bulk": { "supported": false, "maxOperations": 0, "maxPayloadSize": 0 },
        "filter": { "supported": true, "maxResults": MAX_COUNT },
        "changePassword": { "supported": false },
        "sort": { "supported": false },
        "etag": { "supported": false },
        "authenticationSchemes": [{
            "type": "oauthbearertoken",
            "name": "Access key",
            "description": "An access key issued at deploy time for the role scim.yaml names (donat auth key).",
            "primary": true
        }],
        "meta": { "resourceType": "ServiceProviderConfig", "location": format!("{PREFIX}/ServiceProviderConfig") }
    })
}

fn resource_types(scim: &ScimMetadata) -> Json {
    let resource_type = |name: &str, endpoint: &str, schema: &str| {
        json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ResourceType"],
            "id": name,
            "name": name,
            "endpoint": endpoint,
            "schema": schema,
            "meta": { "resourceType": "ResourceType", "location": format!("{PREFIX}/ResourceTypes/{name}") }
        })
    };
    let mut resources = vec![resource_type("User", "/Users", USER_SCHEMA)];
    if !scim.groups.is_empty() {
        resources.push(resource_type("Group", "/Groups", GROUP_SCHEMA));
    }
    json!({
        "schemas": [LIST_SCHEMA],
        "totalResults": resources.len(),
        "Resources": resources,
    })
}

fn schemas(scim: &ScimMetadata) -> Json {
    let attribute = |name: &str, kind: &str, required: bool, mutability: &str| {
        json!({ "name": name, "type": kind, "multiValued": false, "required": required,
                "caseExact": false, "mutability": mutability, "returned": "default", "uniqueness": if name == "userName" { "server" } else { "none" } })
    };
    // A reference to a member or a group: what `members` and a User's
    // `groups` are made of.
    let reference = |name: &str, mutability: &str, description: &str| {
        json!({ "name": name, "type": "complex", "multiValued": true, "required": false,
                "mutability": mutability, "returned": "default", "description": description,
                "subAttributes": [
                    attribute("value", "string", false, mutability),
                    attribute("display", "string", false, "readOnly"),
                    { "name": "$ref", "type": "reference", "multiValued": false, "required": false,
                      "caseExact": false, "mutability": mutability, "returned": "default", "uniqueness": "none" },
                    attribute("type", "string", false, "readOnly")
                ] })
    };
    let mut resources = vec![json!({
        "schemas": ["urn:ietf:params:scim:schemas:core:2.0:Schema"],
        "id": USER_SCHEMA,
        "name": "User",
        "description": "A person this deployment lets in.",
        "attributes": [
            attribute("userName", "string", true, "readWrite"),
            attribute("displayName", "string", false, "readWrite"),
            attribute("active", "boolean", false, "readWrite"),
            { "name": "name", "type": "complex", "multiValued": false, "required": false, "mutability": "readWrite", "returned": "default",
              "subAttributes": [attribute("formatted", "string", false, "readWrite")] },
            { "name": "emails", "type": "complex", "multiValued": true, "required": false, "mutability": "readWrite", "returned": "default",
              "subAttributes": [attribute("value", "string", false, "readWrite"), attribute("primary", "boolean", false, "readWrite")] },
            { "name": "roles", "type": "complex", "multiValued": true, "required": false, "mutability": "readOnly", "returned": "default",
              "subAttributes": [attribute("value", "string", false, "readOnly")] },
            reference("groups", "readOnly", "The declared group the person's role is, if it is one. Changed through the Group.")
        ],
        "meta": { "resourceType": "Schema", "location": format!("{PREFIX}/Schemas/{USER_SCHEMA}") }
    })];
    if !scim.groups.is_empty() {
        resources.push(json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:Schema"],
            "id": GROUP_SCHEMA,
            "name": "Group",
            "description": "A group declared in scim.yaml: a role, whose members are the people who have it.",
            "attributes": [
                attribute("displayName", "string", true, "readOnly"),
                reference("members", "readWrite", "The people whose role is the group's. A person is in at most one group.")
            ],
            "meta": { "resourceType": "Schema", "location": format!("{PREFIX}/Schemas/{GROUP_SCHEMA}") }
        }));
    }
    json!({
        "schemas": [LIST_SCHEMA],
        "totalResults": resources.len(),
        "Resources": resources,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_is_an_equality_on_one_attribute() {
        assert_eq!(
            parse_filter("userName eq \"Ada@Example.com\"", USER_FILTERS).unwrap(),
            ("username".to_string(), "Ada@Example.com".to_string())
        );
        assert_eq!(
            parse_filter("id EQ \"42\"", USER_FILTERS).unwrap(),
            ("id".to_string(), "42".to_string())
        );
        for refused in [
            "userName co \"a\"",
            "userName eq a",
            "userName",
            "active eq true and id eq \"1\"",
        ] {
            assert_eq!(
                parse_filter(refused, USER_FILTERS).map_err(|error| error.scim_type),
                Err(Some("invalidFilter")),
                "{refused}"
            );
        }
    }

    #[test]
    fn list_parameters_have_bounds() {
        let params =
            Params::parse("startIndex=0&count=1000&filter=userName%20eq%20%22a%40b.c%22").unwrap();
        assert_eq!(params.start_index, 1);
        assert_eq!(params.count, MAX_COUNT);
        assert_eq!(params.filter.as_deref(), Some("userName eq \"a@b.c\""));
        assert!(Params::parse("count=many").is_err());
    }

    #[test]
    fn a_resource_says_who_the_person_is() {
        let person = Person::from_resource(&json!({
            "schemas": [USER_SCHEMA],
            "userName": " Ada@Example.COM ",
            "name": { "givenName": "Ada", "familyName": "Lovelace" },
            "active": "False",
            "externalId": "ignored"
        }))
        .unwrap();
        assert_eq!(
            person,
            Person {
                email: Some("ada@example.com".to_string()),
                alias: Some(Some("Ada Lovelace".to_string())),
                active: Some(false),
            }
        );
        // The primary address stands in for a missing userName.
        let person = Person::from_resource(&json!({
            "emails": [{ "value": "x@y.org" }, { "value": "Grace@Navy.mil", "primary": true }]
        }))
        .unwrap();
        assert_eq!(person.email.as_deref(), Some("grace@navy.mil"));
        assert_eq!(
            Person::from_resource(&json!({ "userName": "a@b.c", "password": "p" }))
                .unwrap_err()
                .scim_type,
            Some("invalidValue")
        );
        assert!(Person::from_resource(&json!({ "userName": "not an address" })).is_err());
    }

    #[test]
    fn a_patch_takes_paths_and_value_objects() {
        let person = Person::from_patch(&json!({
            "schemas": [PATCH_SCHEMA],
            "Operations": [
                { "op": "Replace", "path": "active", "value": "False" },
                { "op": "replace", "value": { "displayName": "Ada L.", "title": "ignored" } },
                { "op": "add", "path": "emails[type eq \"work\"].value", "value": "ADA@mail.org" }
            ]
        }))
        .unwrap();
        // The mail a provider sends beside the sign-in name never re-addresses
        // the person: only userName does.
        assert_eq!(
            person,
            Person {
                email: None,
                alias: Some(Some("Ada L.".to_string())),
                active: Some(false),
            }
        );
        let renamed = Person::from_patch(&json!({ "Operations": [
            { "op": "replace", "path": "urn:ietf:params:scim:schemas:core:2.0:User:userName", "value": "Ada@New.org" },
            { "op": "replace", "path": "urn:ietf:params:scim:schemas:core:2.0:User:active", "value": false }
        ] }))
        .unwrap();
        assert_eq!(renamed.email.as_deref(), Some("ada@new.org"));
        assert_eq!(renamed.active, Some(false));
        let removed = Person::from_patch(
            &json!({ "Operations": [{ "op": "remove", "path": "displayName" }] }),
        )
        .unwrap();
        assert_eq!(removed.alias, Some(None));
        assert!(
            Person::from_patch(&json!({ "Operations": [{ "op": "move", "path": "active" }] }))
                .is_err()
        );
        assert!(Person::from_patch(&json!({})).is_err());
    }

    #[test]
    fn a_graphql_refusal_is_a_scim_status() {
        let error = |code: &str| json!({ "message": "m", "extensions": { "code": code } });
        assert_eq!(
            graphql_error(&error("constraint-violation")).status,
            StatusCode::BAD_REQUEST
        );
        let unique = json!({ "message": "Uniqueness violation. duplicate key", "extensions": { "code": "constraint-violation" } });
        assert_eq!(graphql_error(&unique).status, StatusCode::CONFLICT);
        assert_eq!(
            graphql_error(&error("validation-failed")).status,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            graphql_error(&error("data-exception")).status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            graphql_error(&error("unexpected")).status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[test]
    fn an_address_follows_the_tables_rule() {
        for good in ["a@b.co", "first.last@sub.example.org"] {
            assert!(address(&json!(good)).is_ok(), "{good}");
        }
        for bad in ["a@b@c.d", "a@b.", "a@.b", "@b.c", "a b@c.d", "a@bc"] {
            assert!(address(&json!(bad)).is_err(), "{bad}");
        }
    }

    fn engineering() -> ScimGroup {
        ScimGroup {
            name: "Engineering".to_string(),
            role: "engineer".to_string(),
        }
    }

    #[test]
    fn a_group_patch_is_read_as_each_provider_sends_it() {
        let group = engineering();
        // Entra ID: add by value, remove by a filtered path.
        let entra = membership_changes(
            &json!({ "schemas": [PATCH_SCHEMA], "Operations": [
                { "op": "Add", "path": "members", "value": [{ "value": "u1" }, { "value": "u2" }] },
                { "op": "Remove", "path": "members[value eq \"u1\"]" }
            ] }),
            &group,
        )
        .unwrap();
        assert_eq!(
            entra,
            vec![
                Change::Add(vec!["u1".to_string(), "u2".to_string()]),
                Change::Remove(vec!["u1".to_string()])
            ]
        );
        // Okta: replace without a path, the name repeated in another case.
        let okta = membership_changes(
            &json!({ "Operations": [
                { "op": "replace", "value": { "id": "engineer", "displayName": "engineering", "members": [{ "value": "u3", "display": "c@d.org" }] } }
            ] }),
            &group,
        )
        .unwrap();
        assert_eq!(okta, vec![Change::Replace(vec!["u3".to_string()])]);
        // Google and others: remove by value, or everybody.
        let removed = membership_changes(
            &json!({ "Operations": [
                { "op": "remove", "path": "urn:ietf:params:scim:schemas:core:2.0:Group:members", "value": [{ "value": "u4" }] },
                { "op": "remove", "path": "members" },
                { "op": "replace", "path": "externalId", "value": "ignored" }
            ] }),
            &group,
        )
        .unwrap();
        assert_eq!(
            removed,
            vec![Change::Remove(vec!["u4".to_string()]), Change::RemoveAll]
        );
        // A name is declared, never changed; a member is added by value.
        for (refused, scim_type) in [
            (
                json!({ "op": "replace", "path": "displayName", "value": "Platform" }),
                "mutability",
            ),
            (
                json!({ "op": "add", "path": "members[value eq \"u1\"]", "value": "x" }),
                "invalidPath",
            ),
            (
                json!({ "op": "remove", "path": "members[display eq \"u1\"]" }),
                "invalidPath",
            ),
            (
                json!({ "op": "add", "path": "members", "value": [{ "display": "no id" }] }),
                "invalidValue",
            ),
            (json!({ "op": "move", "path": "members" }), "invalidSyntax"),
        ] {
            assert_eq!(
                membership_changes(&json!({ "Operations": [refused.clone()] }), &group)
                    .map_err(|error| error.scim_type),
                Err(Some(scim_type)),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_group_filter_joins_equalities_with_and() {
        assert_eq!(
            parse_conjunction("id eq \"engineer\" and members eq \"u 1\"", GROUP_FILTERS).unwrap(),
            vec![
                ("id".to_string(), "engineer".to_string()),
                ("members".to_string(), "u 1".to_string())
            ]
        );
        // An `and` inside a value is the value's.
        assert_eq!(
            parse_conjunction("displayName eq \"R and D\" AND id eq \"x\"", GROUP_FILTERS).unwrap(),
            vec![
                ("displayname".to_string(), "R and D".to_string()),
                ("id".to_string(), "x".to_string())
            ]
        );
        for refused in [
            "id eq \"a\" or id eq \"b\"",
            "id eq \"a\" and",
            "and id eq \"a\"",
        ] {
            assert!(
                parse_conjunction(refused, GROUP_FILTERS).is_err(),
                "{refused}"
            );
        }
    }

    #[test]
    fn members_are_left_out_when_the_provider_says_so() {
        assert!(Params::parse("").unwrap().members);
        assert!(!Params::parse("excludedAttributes=members").unwrap().members);
        assert!(
            !Params::parse(
                "excludedAttributes=urn:ietf:params:scim:schemas:core:2.0:Group:members"
            )
            .unwrap()
            .members
        );
        assert!(!Params::parse("attributes=displayName").unwrap().members);
        assert!(Params::parse("attributes=members.value").unwrap().members);
        assert!(
            !Params::parse("excludedAttributes=members.display")
                .unwrap()
                .members
        );
        assert!(
            Params::parse("attributes=displayName,members")
                .unwrap()
                .members
        );
    }

    #[test]
    fn discovery_lists_groups_only_where_they_are_declared() {
        let mut scim = ScimMetadata {
            role: "provisioner".to_string(),
            default_role: None,
            groups: Vec::new(),
        };
        assert_eq!(resource_types(&scim)["totalResults"], json!(1));
        assert_eq!(schemas(&scim)["totalResults"], json!(1));
        let config = service_provider_config(&scim);
        assert_eq!(
            config[GROUPS_EXTENSION]["groups"]["supported"],
            json!(false)
        );
        scim.groups.push(engineering());
        let types = resource_types(&scim);
        assert_eq!(types["Resources"][1]["endpoint"], json!("/Groups"));
        assert_eq!(schemas(&scim)["Resources"][1]["id"], json!(GROUP_SCHEMA));
        let groups = &service_provider_config(&scim)[GROUPS_EXTENSION]["groups"];
        assert_eq!(
            (
                groups["supported"].clone(),
                groups["create"].clone(),
                groups["delete"].clone()
            ),
            (json!(true), json!(false), json!(false))
        );
        assert_eq!(
            groups["declared"],
            json!([{ "id": "engineer", "displayName": "Engineering", "role": "engineer" }])
        );
    }

    #[test]
    fn an_id_and_a_pattern_are_escaped() {
        assert_eq!(encoded("google-oauth2|123"), "google-oauth2%7C123");
        assert_eq!(encoded("1377aa8c-f269"), "1377aa8c-f269");
        assert_eq!(like_literal("a_b%c\\d@x.org"), "a\\_b\\%c\\\\d@x.org");
    }
}
