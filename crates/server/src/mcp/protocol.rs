//! Which MCP revision a request speaks, and what that changes about its answer
//! (spec 015, ADR 026).
//!
//! `/mcp` serves two eras on one endpoint. A request whose params carry the
//! 2026-07-28 per-request `_meta` is **modern**: it is checked against the
//! `MCP-Protocol-Version`, `Mcp-Method` and `Mcp-Name` headers, its result is
//! enveloped (`resultType`, the server's identity in `_meta`), and nothing is
//! remembered between requests. Every other request is **legacy** and is
//! answered exactly as before; `initialize` — a handshake, which only legacy
//! revisions have — negotiates `2025-06-18` or `2025-11-25`.

use axum::http::{HeaderMap, StatusCode};
use base64::Engine as _;
use serde_json::{Map as JsonMap, Value as Json, json};

/// The revision a modern request speaks.
pub const MODERN_VERSION: &str = "2026-07-28";
/// The revisions an `initialize` handshake may settle on, newest first.
pub const LEGACY_VERSIONS: [&str; 2] = ["2025-11-25", "2025-06-18"];
/// Every revision served, newest first, as `server/discover` and the
/// unsupported-version error list them.
pub const SUPPORTED_VERSIONS: [&str; 3] = [MODERN_VERSION, "2025-11-25", "2025-06-18"];

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_CLIENT_INFO: &str = "io.modelcontextprotocol/clientInfo";
const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

const VERSION_HEADER: &str = "MCP-Protocol-Version";
const METHOD_HEADER: &str = "Mcp-Method";
const NAME_HEADER: &str = "Mcp-Name";

/// What a modern request declared about its client, read from its `_meta`.
/// Nothing of it outlives the request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientCapabilities {
    pub elicitation_form: bool,
    pub elicitation_url: bool,
    pub extensions: std::collections::BTreeSet<String>,
}

/// The era a request is served in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Era {
    /// Answered as before. `version` is the header's, once checked.
    Legacy,
    /// 2026-07-28, with what the client declared.
    Modern(ClientCapabilities),
}

impl Era {
    pub fn is_modern(&self) -> bool {
        matches!(self, Era::Modern(_))
    }
}

/// A request refused before it is answered: the HTTP status, the JSON-RPC
/// error (code, message, optional data), and whether the error carries the
/// request's id or `null`.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub status: StatusCode,
    pub code: i64,
    pub message: String,
    pub data: Option<Json>,
    pub null_id: bool,
}

impl Refusal {
    fn new(status: StatusCode, code: i64, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            data: None,
            null_id: false,
        }
    }

    fn mismatch(what: &str) -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            -32020,
            format!("Header mismatch: {what}"),
        )
    }

    /// The JSON-RPC error body for request `id`.
    pub fn body(&self, id: Json) -> Json {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(data) = &self.data {
            error["data"] = data.clone();
        }
        json!({ "jsonrpc": "2.0", "id": if self.null_id { Json::Null } else { id }, "error": error })
    }
}

/// The value of a singleton header, as text. A missing, repeated or
/// non-text header is `None`: the shape checks that run before the body is
/// read have already refused a repeated one.
fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let first = values.next()?;
    if values.next().is_some() {
        return None;
    }
    first.to_str().ok()
}

/// Whether a parsed request carries the 2026-07-28 `_meta` version: what
/// makes it modern, whatever else is wrong with it.
pub fn is_modern_shaped(req: &Json) -> bool {
    req.get("params")
        .and_then(|params| params.get("_meta"))
        .and_then(|meta| meta.get(META_VERSION))
        .is_some()
}

/// The era of a parsed request that is not `initialize`, and whether its
/// headers agree with it.
///
/// Modern when its params carry the 2026-07-28 `_meta` version; otherwise
/// legacy, where the version header must name a legacy revision.
pub fn classify(req: &Json, method: &str, headers: &HeaderMap) -> Result<Era, Refusal> {
    let params = req.get("params").and_then(Json::as_object);
    let meta = params
        .and_then(|p| p.get("_meta"))
        .and_then(Json::as_object);
    let Some(version) = meta.and_then(|m| m.get(META_VERSION)) else {
        return legacy(headers);
    };
    let meta = meta.expect("a version was read from it");
    // The version a modern request names must be the one modern revision.
    let Some(version) = version.as_str() else {
        return Err(Refusal::new(
            StatusCode::BAD_REQUEST,
            -32602,
            format!("'{META_VERSION}' must be a string"),
        ));
    };
    if version != MODERN_VERSION {
        if !super::is_mcp_protocol_version_shape(version) {
            return Err(Refusal::new(
                StatusCode::BAD_REQUEST,
                -32602,
                "invalid MCP protocol version",
            ));
        }
        let mut refusal = Refusal::new(
            StatusCode::BAD_REQUEST,
            -32022,
            "Unsupported protocol version",
        );
        refusal.data = Some(json!({ "supported": SUPPORTED_VERSIONS, "requested": version }));
        return Err(refusal);
    }
    match header(headers, VERSION_HEADER) {
        None => return Err(Refusal::mismatch("MCP-Protocol-Version header is missing")),
        Some(value) if value != version => {
            return Err(Refusal::mismatch(
                "MCP-Protocol-Version header does not match the request body",
            ));
        }
        Some(_) => {}
    }
    let Some(capabilities) = meta.get(META_CAPABILITIES) else {
        return Err(Refusal::new(
            StatusCode::BAD_REQUEST,
            -32602,
            format!("missing required _meta field '{META_CAPABILITIES}'"),
        ));
    };
    let capabilities = client_capabilities(capabilities)
        .map_err(|msg| Refusal::new(StatusCode::BAD_REQUEST, -32602, msg))?;
    if let Some(info) = meta.get(META_CLIENT_INFO) {
        super::implementation_member(Some(info), META_CLIENT_INFO)
            .map_err(|msg| Refusal::new(StatusCode::BAD_REQUEST, -32602, msg))?;
    }
    match header(headers, METHOD_HEADER) {
        None => return Err(Refusal::mismatch("Mcp-Method header is missing")),
        Some(value) if value != method => {
            return Err(Refusal::mismatch(
                "Mcp-Method header does not match the request body",
            ));
        }
        Some(_) => {}
    }
    let named = match method {
        "tools/call" | "prompts/get" => Some(params.and_then(|p| p.get("name"))),
        "resources/read" => Some(params.and_then(|p| p.get("uri"))),
        _ => None,
    };
    if let Some(target) = named {
        let Some(value) = header(headers, NAME_HEADER) else {
            return Err(Refusal::mismatch("Mcp-Name header is missing"));
        };
        let decoded = decode_header_value(value);
        if decoded.is_none() || target.and_then(Json::as_str) != decoded.as_deref() {
            return Err(Refusal::mismatch(
                "Mcp-Name header does not match the request body",
            ));
        }
    }
    Ok(Era::Modern(capabilities))
}

/// A request without the modern `_meta`: its version header must name a
/// legacy revision. One that says 2026-07-28 is a modern request that lost
/// its `_meta`.
fn legacy(headers: &HeaderMap) -> Result<Era, Refusal> {
    let Some(version) = header(headers, VERSION_HEADER) else {
        let mut refusal = Refusal::new(
            StatusCode::BAD_REQUEST,
            -32602,
            "missing MCP protocol version header",
        );
        refusal.null_id = true;
        return Err(refusal);
    };
    if version == MODERN_VERSION {
        return Err(Refusal::new(
            StatusCode::BAD_REQUEST,
            -32602,
            format!("missing required _meta field '{META_VERSION}'"),
        ));
    }
    if LEGACY_VERSIONS.contains(&version) {
        Ok(Era::Legacy)
    } else {
        let mut refusal = Refusal::new(
            StatusCode::BAD_REQUEST,
            -32602,
            "unsupported MCP protocol version",
        );
        refusal.null_id = true;
        Err(refusal)
    }
}

/// Whether a notification's version header names a served revision. A
/// notification carries no `_meta` the revision requires, so any served
/// revision will do.
pub fn notification_version(headers: &HeaderMap) -> Result<(), &'static str> {
    match header(headers, VERSION_HEADER) {
        None => Err("missing MCP protocol version header"),
        Some(version) if SUPPORTED_VERSIONS.contains(&version) => Ok(()),
        Some(_) => Err("unsupported MCP protocol version"),
    }
}

/// The version an `initialize` handshake settles on: the one asked for when
/// it is a legacy revision served, otherwise the newest legacy one.
pub fn negotiate_legacy(asked: &str) -> &'static str {
    LEGACY_VERSIONS
        .iter()
        .find(|version| **version == asked)
        .copied()
        .unwrap_or(LEGACY_VERSIONS[0])
}

/// `clientCapabilities`, checked: every capability an object, the
/// elicitation modes objects, and `extensions` an object of objects. Messages
/// name the key path, never a value.
fn client_capabilities(value: &Json) -> Result<ClientCapabilities, String> {
    let path = META_CAPABILITIES;
    let Some(map) = value.as_object() else {
        return Err(format!("'{path}' must be an object"));
    };
    let mut capabilities = ClientCapabilities::default();
    for (key, value) in map {
        let Some(inner) = value.as_object() else {
            return Err(format!("'{path}.{key}' must be an object"));
        };
        match key.as_str() {
            "elicitation" => {
                // An empty object is form mode: "equivalent to { form: {} }".
                if inner.is_empty() {
                    capabilities.elicitation_form = true;
                }
                for mode in ["form", "url"] {
                    if let Some(member) = inner.get(mode) {
                        if !member.is_object() {
                            return Err(format!("'{path}.elicitation.{mode}' must be an object"));
                        }
                        if mode == "form" {
                            capabilities.elicitation_form = true;
                        } else {
                            capabilities.elicitation_url = true;
                        }
                    }
                }
            }
            "extensions" => {
                for (name, member) in inner {
                    if !member.is_object() {
                        return Err(format!("'{path}.extensions' values must be objects"));
                    }
                    capabilities.extensions.insert(name.clone());
                }
            }
            _ => {}
        }
    }
    Ok(capabilities)
}

/// A header value as the revision encodes one: plain, or the
/// `=?base64?…?=` sentinel around standard Base64 of UTF-8 text. `None` for a
/// sentinel that does not decode.
pub fn decode_header_value(value: &str) -> Option<String> {
    let Some(encoded) = value
        .strip_prefix("=?base64?")
        .and_then(|rest| rest.strip_suffix("?="))
    else {
        return Some(value.to_string());
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// The server's identity, as a modern result's `_meta` carries it.
fn server_info() -> Json {
    json!({ "name": "donat", "version": env!("CARGO_PKG_VERSION") })
}

/// A result as `era` answers it: unchanged for legacy; for modern,
/// `resultType: complete` (unless the result already says what it is) and
/// the server's identity merged into `_meta` without overwriting a key the
/// result set.
pub fn envelope(era: &Era, mut result: Json) -> Json {
    if !era.is_modern() {
        return result;
    }
    let Some(map) = result.as_object_mut() else {
        return result;
    };
    map.entry("resultType".to_string())
        .or_insert_with(|| json!("complete"));
    let meta = map
        .entry("_meta".to_string())
        .or_insert_with(|| Json::Object(JsonMap::new()));
    if let Some(meta) = meta.as_object_mut() {
        meta.entry(META_SERVER_INFO.to_string())
            .or_insert_with(server_info);
    }
    result
}

/// A cacheable result: how long a client may reuse it, and for whom.
pub fn cacheable(mut result: Json, ttl_ms: u64, scope: &str) -> Json {
    if let Some(map) = result.as_object_mut() {
        map.insert("ttlMs".to_string(), json!(ttl_ms));
        map.insert("cacheScope".to_string(), json!(scope));
    }
    result
}

/// `server/discover`: what the engine serves, public like `initialize`'s
/// instructions.
pub fn discover_result(instructions: Option<&str>, skills: bool) -> Json {
    let mut result = json!({
        "supportedVersions": SUPPORTED_VERSIONS,
        "capabilities": { "tools": {} },
    });
    // A deployment that serves skills to any role says so; which skills is
    // each role's own answer (spec 016).
    if skills {
        result["capabilities"] = json!({
            "tools": {},
            "resources": {},
            "extensions": { "io.modelcontextprotocol/skills": {} }
        });
    }
    if let Some(instructions) = instructions {
        result["instructions"] = Json::String(instructions.to_string());
    }
    cacheable(result, 300_000, "public")
}

/// What a modern `tools/call` may be asked of its user, and what the user
/// already answered: the client's elicitation modes and the request's
/// `inputResponses`. Set for the duration of one call (spec 017).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Elicitation {
    pub form: bool,
    /// The client can send its user to a URL and come back (URL mode).
    pub url: bool,
    pub responses: JsonMap<String, Json>,
}

tokio::task_local! {
    static ELICITATION: Elicitation;
}

/// Run `call` with `elicitation` readable by everything it calls; with
/// `None` — a legacy request — nothing may be asked.
pub async fn eliciting<F: std::future::Future>(
    elicitation: Option<Elicitation>,
    call: F,
) -> F::Output {
    match elicitation {
        Some(elicitation) => ELICITATION.scope(elicitation, call).await,
        None => call.await,
    }
}

/// The elicitation of the call being answered, when its client may be asked
/// in form mode.
pub fn form_elicitation() -> Option<Elicitation> {
    ELICITATION
        .try_with(Clone::clone)
        .ok()
        .filter(|elicitation| elicitation.form)
}

/// The elicitation of the call being answered, when its client may be sent
/// to a URL (URL mode): what connecting an account needs, since its secret
/// must never pass through the client (ADR api-surfaces/033).
pub fn url_elicitation() -> Option<Elicitation> {
    ELICITATION
        .try_with(Clone::clone)
        .ok()
        .filter(|elicitation| elicitation.url)
}

/// An `InputRequiredResult` asking the user, in URL mode, to visit `url` and
/// come back, under the key `key`. `elicitation_id` names this request; the
/// retried call carries the user's answer under `key`, and the engine issues
/// no `requestState`.
pub fn ask_url(key: &str, message: &str, url: &str, elicitation_id: &str) -> Json {
    json!({
        "resultType": "input_required",
        "inputRequests": {
            key: {
                "method": "elicitation/create",
                "params": {
                    "mode": "url",
                    "message": message,
                    "url": url,
                    "elicitationId": elicitation_id
                }
            }
        }
    })
}

/// The `inputResponses` of a modern `tools/call`, shape already checked by
/// [`modern_call_params`].
pub fn input_responses(params: &Json) -> JsonMap<String, Json> {
    params
        .get("inputResponses")
        .and_then(Json::as_object)
        .cloned()
        .unwrap_or_default()
}

/// An `InputRequiredResult` asking the user, in form mode, for what
/// `requested_schema` describes, under the key `key`. The engine issues no
/// `requestState`: the retried call carries everything it needs.
pub fn ask_form(key: &str, message: &str, requested_schema: Json) -> Json {
    json!({
        "resultType": "input_required",
        "inputRequests": {
            key: {
                "method": "elicitation/create",
                "params": { "mode": "form", "message": message, "requestedSchema": requested_schema }
            }
        }
    })
}

/// What the user answered under `key`: accepted with its content, declined
/// (or dismissed), or not answered in a shape the engine can use.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Accepted(JsonMap<String, Json>),
    Declined,
    Unanswered,
}

pub fn answer(responses: &JsonMap<String, Json>, key: &str) -> Answer {
    let Some(response) = responses.get(key) else {
        return Answer::Unanswered;
    };
    match response.get("action").and_then(Json::as_str) {
        Some("accept") => Answer::Accepted(
            response
                .get("content")
                .and_then(Json::as_object)
                .cloned()
                .unwrap_or_default(),
        ),
        Some("decline" | "cancel") => Answer::Declined,
        _ => Answer::Unanswered,
    }
}

/// A modern `tools/call`'s parameters with what the revision added taken
/// out: `inputResponses` the engine never asked for is ignored (its shape
/// still checked), and a `requestState` is refused, because the engine never
/// issues one and so has nothing to verify it against.
pub fn modern_call_params(params: &Json) -> Result<Json, String> {
    let mut params = params.clone();
    let Some(map) = params.as_object_mut() else {
        return Ok(params);
    };
    if map.contains_key("requestState") {
        return Err("'requestState' was not issued by this server".to_string());
    }
    if let Some(responses) = map.remove("inputResponses") {
        let Some(responses) = responses.as_object() else {
            return Err("'inputResponses' must be an object".to_string());
        };
        if responses.values().any(|value| !value.is_object()) {
            return Err("'inputResponses' values must be objects".to_string());
        }
    }
    Ok(params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (k, v) in pairs {
            map.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        map
    }

    fn modern(method: &str, params: Json) -> Json {
        let mut params = params;
        params["_meta"] = json!({ META_VERSION: MODERN_VERSION, META_CAPABILITIES: {} });
        json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
    }

    #[test]
    fn classify_sorts_requests_into_eras() {
        let legacy_req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        assert_eq!(
            classify(
                &legacy_req,
                "tools/list",
                &headers(&[("mcp-protocol-version", "2025-11-25")])
            ),
            Ok(Era::Legacy)
        );
        let refused = classify(
            &legacy_req,
            "tools/list",
            &headers(&[("mcp-protocol-version", "2024-11-05")]),
        )
        .unwrap_err();
        assert_eq!((refused.code, refused.null_id), (-32602, true));
        let refused = classify(
            &legacy_req,
            "tools/list",
            &headers(&[("mcp-protocol-version", "2026-07-28")]),
        )
        .unwrap_err();
        assert_eq!((refused.code, refused.null_id), (-32602, false));

        let req = modern("tools/list", json!({}));
        let ok = headers(&[
            ("mcp-protocol-version", "2026-07-28"),
            ("mcp-method", "tools/list"),
        ]);
        assert!(classify(&req, "tools/list", &ok).unwrap().is_modern());
        assert_eq!(
            classify(
                &req,
                "tools/list",
                &headers(&[("mcp-method", "tools/list")])
            )
            .unwrap_err()
            .code,
            -32020
        );
        assert_eq!(
            classify(
                &req,
                "tools/list",
                &headers(&[("mcp-protocol-version", "2026-07-28")])
            )
            .unwrap_err()
            .message,
            "Header mismatch: Mcp-Method header is missing"
        );

        let call = modern("tools/call", json!({ "name": "query" }));
        let call_headers = |name: &str| {
            headers(&[
                ("mcp-protocol-version", "2026-07-28"),
                ("mcp-method", "tools/call"),
                ("mcp-name", name),
            ])
        };
        assert!(classify(&call, "tools/call", &call_headers("query")).is_ok());
        assert!(classify(&call, "tools/call", &call_headers("=?base64?cXVlcnk=?=")).is_ok());
        assert_eq!(
            classify(&call, "tools/call", &call_headers("insert"))
                .unwrap_err()
                .code,
            -32020
        );
        assert_eq!(
            classify(&call, "tools/call", &call_headers("=?base64?!!?="))
                .unwrap_err()
                .code,
            -32020
        );
    }

    #[test]
    fn an_unserved_version_is_named_with_what_is_served() {
        let mut req = modern("tools/list", json!({}));
        req["params"]["_meta"][META_VERSION] = json!("2027-01-01");
        let refused = classify(&req, "tools/list", &HeaderMap::new()).unwrap_err();
        assert_eq!(refused.code, -32022);
        assert_eq!(
            refused.data,
            Some(json!({ "supported": SUPPORTED_VERSIONS, "requested": "2027-01-01" }))
        );
        req["params"]["_meta"][META_VERSION] = json!("not-a-version");
        assert_eq!(
            classify(&req, "tools/list", &HeaderMap::new())
                .unwrap_err()
                .code,
            -32602
        );
    }

    #[test]
    fn negotiate_legacy_settles_on_a_legacy_version() {
        assert_eq!(negotiate_legacy("2025-06-18"), "2025-06-18");
        assert_eq!(negotiate_legacy("2025-11-25"), "2025-11-25");
        assert_eq!(negotiate_legacy("2024-11-05"), "2025-11-25");
        assert_eq!(negotiate_legacy("2026-07-28"), "2025-11-25");
    }

    #[test]
    fn header_values_decode_from_the_sentinel() {
        assert_eq!(decode_header_value("plain").as_deref(), Some("plain"));
        assert_eq!(
            decode_header_value("=?base64?cXVlcnk=?=").as_deref(),
            Some("query")
        );
        assert_eq!(decode_header_value("=?base64?!!?="), None);
        assert_eq!(decode_header_value("=?base64?/w==?="), None);
        assert_eq!(
            decode_header_value("=?base64?").as_deref(),
            Some("=?base64?")
        );
    }

    #[test]
    fn envelope_is_identity_for_legacy_and_merges_for_modern() {
        let result = json!({ "tools": [], "_meta": { "kept": true } });
        assert_eq!(envelope(&Era::Legacy, result.clone()), result);
        let enveloped = envelope(&Era::Modern(ClientCapabilities::default()), result);
        assert_eq!(enveloped["resultType"], json!("complete"));
        assert_eq!(enveloped["_meta"]["kept"], json!(true));
        assert_eq!(enveloped["_meta"][META_SERVER_INFO], server_info());
        let input = envelope(
            &Era::Modern(ClientCapabilities::default()),
            json!({ "resultType": "input_required" }),
        );
        assert_eq!(input["resultType"], json!("input_required"));
    }

    #[test]
    fn capabilities_are_read_and_checked() {
        let read = client_capabilities(&json!({
            "elicitation": { "form": {}, "url": {} },
            "extensions": { "io.modelcontextprotocol/skills": {} }
        }))
        .unwrap();
        assert!(read.elicitation_form && read.elicitation_url);
        // `{}` is form mode, as the revision says.
        let empty = client_capabilities(&json!({ "elicitation": {} })).unwrap();
        assert!(empty.elicitation_form && !empty.elicitation_url);
        let url_only = client_capabilities(&json!({ "elicitation": { "url": {} } })).unwrap();
        assert!(!url_only.elicitation_form);
        assert!(read.extensions.contains("io.modelcontextprotocol/skills"));
        assert_eq!(
            client_capabilities(&json!({ "elicitation": "yes" })).unwrap_err(),
            "'io.modelcontextprotocol/clientCapabilities.elicitation' must be an object"
        );
        assert!(client_capabilities(&json!({ "extensions": { "x": 1 } })).is_err());
    }

    #[test]
    fn discover_says_every_version_served() {
        let result = discover_result(None, false);
        assert_eq!(result["supportedVersions"], json!(SUPPORTED_VERSIONS));
        assert!(result.get("instructions").is_none());
        assert_eq!(
            discover_result(Some("x"), false)["instructions"],
            json!("x")
        );
        assert_eq!(
            discover_result(None, true)["capabilities"]["extensions"],
            json!({ "io.modelcontextprotocol/skills": {} })
        );
    }

    #[test]
    fn modern_call_params_drop_input_responses_and_refuse_state() {
        let cleaned =
            modern_call_params(&json!({ "name": "q", "inputResponses": { "a": {} } })).unwrap();
        assert_eq!(cleaned, json!({ "name": "q" }));
        assert_eq!(
            modern_call_params(&json!({ "name": "q", "requestState": "x" })).unwrap_err(),
            "'requestState' was not issued by this server"
        );
        assert!(modern_call_params(&json!({ "inputResponses": { "a": 1 } })).is_err());
    }

    #[test]
    fn an_answer_is_accepted_declined_or_not_given() {
        let responses = json!({
            "a": { "action": "accept", "content": { "reason": "stock" } },
            "d": { "action": "decline" },
            "c": { "action": "cancel" },
            "x": { "action": "maybe" }
        });
        let responses = responses.as_object().unwrap();
        assert_eq!(
            answer(responses, "a"),
            Answer::Accepted(json!({ "reason": "stock" }).as_object().unwrap().clone())
        );
        assert_eq!(answer(responses, "d"), Answer::Declined);
        assert_eq!(answer(responses, "c"), Answer::Declined);
        assert_eq!(answer(responses, "x"), Answer::Unanswered);
        assert_eq!(answer(responses, "missing"), Answer::Unanswered);
        let asked = ask_form(
            "approval",
            "Send it?",
            json!({ "type": "object", "properties": {} }),
        );
        assert_eq!(asked["resultType"], json!("input_required"));
        assert_eq!(
            asked["inputRequests"]["approval"]["method"],
            json!("elicitation/create")
        );
        assert_eq!(
            asked["inputRequests"]["approval"]["params"]["mode"],
            json!("form")
        );
        assert!(asked.get("requestState").is_none());
    }

    #[tokio::test]
    async fn only_a_url_capable_call_is_sent_to_a_url() {
        let url_only = Elicitation {
            form: false,
            url: true,
            responses: JsonMap::new(),
        };
        assert_eq!(
            eliciting(Some(url_only.clone()), async { url_elicitation() }).await,
            Some(url_only.clone())
        );
        assert_eq!(
            eliciting(Some(url_only), async { form_elicitation() }).await,
            None
        );
        let form_only = Elicitation {
            form: true,
            url: false,
            responses: JsonMap::new(),
        };
        assert_eq!(
            eliciting(Some(form_only), async { url_elicitation() }).await,
            None
        );
        let asked = ask_url(
            "connect",
            "Connect.",
            "https://ops.example/connect/jira",
            "e-1",
        );
        assert_eq!(asked["resultType"], json!("input_required"));
        assert_eq!(
            asked["inputRequests"]["connect"],
            json!({
                "method": "elicitation/create",
                "params": {
                    "mode": "url",
                    "message": "Connect.",
                    "url": "https://ops.example/connect/jira",
                    "elicitationId": "e-1"
                }
            })
        );
    }

    #[tokio::test]
    async fn only_a_form_capable_call_may_be_asked() {
        assert_eq!(form_elicitation(), None);
        let form = Elicitation {
            form: true,
            url: false,
            responses: JsonMap::new(),
        };
        assert_eq!(
            eliciting(Some(form.clone()), async { form_elicitation() }).await,
            Some(form)
        );
        let none = Elicitation {
            form: false,
            url: false,
            responses: JsonMap::new(),
        };
        assert_eq!(
            eliciting(Some(none), async { form_elicitation() }).await,
            None
        );
        assert_eq!(eliciting(None, async { form_elicitation() }).await, None);
    }
}
