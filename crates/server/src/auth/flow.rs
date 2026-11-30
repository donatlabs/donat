//! One sign-in run through a provider, and the cookies around it.
//!
//! Standard OAuth 2.1: authorization code with PKCE (S256), a `state` bound
//! to the browser through a short-lived cookie, and a return path that must be
//! a path on this origin. Every run this engine starts goes through
//! [`begin`], for every provider, and there is no configuration that turns
//! any part of it off.

use base64::Engine as _;
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};

/// The cookie carrying a run's `state`, PKCE verifier, provider and return
/// path between `/sso/login` and `/sso/callback`. Deliberately not the session
/// cookie: it is short-lived, and it is cleared the moment the callback
/// consumes it.
const FLOW_COOKIE: &str = "donat_auth_flow";
/// And over HTTPS. The `__Host-` prefix makes a browser refuse the cookie
/// unless it is `Secure`, host-only and set for `/`, so a page on a sibling
/// host — another customer's application under the same registrable domain
/// — cannot plant a run of its own choosing and have this host's callback
/// complete it into the attacker's account.
const SECURE_FLOW_COOKIE: &str = "__Host-donat_auth_flow";

/// The longest return path a run remembers. It travels in the flow cookie,
/// and a cookie a browser refuses for its size is a sign-in that fails as
/// "no run in progress" with nothing to say why; past this, the browser is
/// returned to the start page instead.
const MAX_RETURN_PATH: usize = 2_000;

/// How long a browser may take to finish a sign-in before the run expires.
pub const FLOW_TTL_SECONDS: u64 = 600;

/// One authorization run: where to send the browser, and what the callback
/// will need to recognise it again.
pub struct Authorization {
    pub url: String,
    pub state: String,
    pub verifier: String,
}

/// `bytes` of randomness, base64url without padding.
pub fn random_urlsafe(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    SystemRandom::new()
        .fill(&mut buffer)
        .expect("the system random source produces a nonce");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buffer)
}

/// Build the authorization request. 32 random bytes each for `state` and the
/// PKCE verifier — 43 base64url characters, inside RFC 7636's 43..=128.
pub fn begin(
    authorization_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    scopes: &[String],
) -> Authorization {
    let state = random_urlsafe(32);
    let verifier = random_urlsafe(32);
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(digest(&SHA256, verifier.as_bytes()).as_ref());

    let mut url =
        url::Url::parse(authorization_endpoint).expect("the configuration validated this");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", &scopes.join(" "))
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");

    Authorization {
        url: url.to_string(),
        state,
        verifier,
    }
}

/// Where to send the browser once it is signed in.
///
/// Only a path on this origin is accepted. A route that forwards to whatever
/// `?redirect=` says is an open redirect, and an open redirect on the route
/// that mints sessions is worth more to an attacker than most bugs:
/// `//evil.example` and `https://evil.example` are both refused, and anything
/// unparseable falls back to the root.
///
/// Control characters are refused too, and not for tidiness: a browser drops
/// tabs and newlines while parsing a URL, so `/<tab>/evil.example` *is*
/// `//evil.example` by the time it is followed.
pub fn local_redirect(requested: Option<&str>) -> String {
    match requested {
        Some(path)
            if path.len() <= MAX_RETURN_PATH
                && path.starts_with('/')
                && !path.starts_with("//")
                && !path.contains('\\')
                && !path.chars().any(|c| c.is_control()) =>
        {
            path.to_string()
        }
        _ => "/".to_string(),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Flow {
    state: String,
    verifier: String,
    redirect: String,
    /// Which configured provider this run was started with. The callback
    /// exchanges the code there and nowhere else.
    provider: String,
    /// Unix seconds. A run older than [`FLOW_TTL_SECONDS`] is refused.
    started: u64,
}

/// The `Set-Cookie` that carries a run. Host-only, `HttpOnly` and
/// `SameSite=Lax`: Lax rather than Strict because the callback arrives as a
/// top-level navigation from the provider, which a Strict cookie would not
/// accompany.
pub fn flow_cookie(
    state: &str,
    verifier: &str,
    redirect: &str,
    provider: &str,
    now: u64,
    secure: bool,
) -> String {
    let flow = Flow {
        state: state.to_string(),
        verifier: verifier.to_string(),
        redirect: redirect.to_string(),
        provider: provider.to_string(),
        started: now,
    };
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(serde_json::to_vec(&flow).expect("a flow serializes"));
    format!(
        "{}={encoded}; Path=/; Max-Age={FLOW_TTL_SECONDS}; HttpOnly; SameSite=Lax{}",
        flow_cookie_name(secure),
        if secure { "; Secure" } else { "" }
    )
}

/// One cookie's value from a request.
///
/// Every `Cookie` header is read, not only the first: over HTTP/2 a browser
/// may send each cookie as a header field of its own.
pub fn request_cookie(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|value| cookie_value(value, name))
}

/// Read one cookie's value out of a `Cookie:` header.
pub fn cookie_value(header: &str, name: &str) -> Option<String> {
    header.split(';').find_map(|part| {
        let part = part.trim();
        part.strip_prefix(&format!("{name}="))
            .map(|value| value.to_string())
    })
}

/// Why a callback could not be turned into a session.
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackError {
    /// The provider reported a failure instead of a code.
    Provider(String),
    /// No run is in progress in this browser, or it expired.
    NoFlow,
    /// The `state` did not match the run this browser started. Either a stale
    /// tab or a forged callback; neither may mint a session.
    StateMismatch,
    /// The redirect carried no `code`.
    NoCode,
}

impl CallbackError {
    pub fn message(&self) -> String {
        match self {
            CallbackError::Provider(code) => {
                format!("the identity provider refused the sign-in: {code}")
            }
            CallbackError::NoFlow => "no sign-in is in progress in this browser".to_string(),
            CallbackError::StateMismatch => {
                "this callback does not belong to the sign-in this browser started".to_string()
            }
            CallbackError::NoCode => {
                "the identity provider returned no authorization code".to_string()
            }
        }
    }
}

/// What a verified callback yields: the code to exchange, the PKCE verifier
/// that proves this browser started the run, the provider it was started
/// with, and where to go afterwards.
#[derive(Debug)]
pub struct VerifiedCallback {
    pub code: String,
    pub verifier: String,
    pub provider: String,
    pub redirect: String,
}

/// Check a callback against the run recorded in the browser's flow cookie.
pub fn verify_callback(
    query: &std::collections::HashMap<String, String>,
    flow_cookie_value: Option<&str>,
    now: u64,
) -> Result<VerifiedCallback, CallbackError> {
    if let Some(error) = query.get("error") {
        return Err(CallbackError::Provider(sanitize_error(error)));
    }
    let Some(raw) = flow_cookie_value else {
        return Err(CallbackError::NoFlow);
    };
    let Some(flow) = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(raw)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Flow>(&bytes).ok())
    else {
        return Err(CallbackError::NoFlow);
    };
    if now.saturating_sub(flow.started) > FLOW_TTL_SECONDS {
        return Err(CallbackError::NoFlow);
    }
    match query.get("state") {
        Some(state) if constant_time_eq(state.as_bytes(), flow.state.as_bytes()) => {}
        _ => return Err(CallbackError::StateMismatch),
    }
    let Some(code) = query.get("code").filter(|code| !code.is_empty()) else {
        return Err(CallbackError::NoCode);
    };
    Ok(VerifiedCallback {
        code: code.clone(),
        verifier: flow.verifier,
        provider: flow.provider,
        redirect: local_redirect(Some(&flow.redirect)),
    })
}

/// Compare two byte strings without stopping at the first difference.
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

/// A provider's `error` is a short machine code by specification, but it is
/// also a query parameter anybody can write. Keep what a code is made of and
/// drop the rest, so it can be shown without being markup.
fn sanitize_error(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "invalid_request".to_string()
    } else {
        cleaned
    }
}

/// An `Authorization: Basic` value for a client id and secret, form-urlencoded
/// before they are joined as RFC 6749 §2.3.1 requires.
pub fn basic_authorization(client_id: &str, secret: &str) -> String {
    let credentials = format!("{}:{}", form_urlencode(client_id), form_urlencode(secret));
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(credentials)
    )
}

fn form_urlencode(raw: &str) -> String {
    raw.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            b' ' => "+".to_string(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

/// The `Set-Cookie` for a session.
///
/// `HttpOnly` because no script needs to read it and every script would be
/// able to exfiltrate it; `SameSite=Lax` so an ordinary link into the panel
/// still arrives authenticated while a cross-site POST does not.
pub fn session_cookie(name: &str, token: &str, expires_in: Option<u64>, secure: bool) -> String {
    let mut cookie = format!("{name}={token}; Path=/; HttpOnly; SameSite=Lax");
    if let Some(seconds) = expires_in {
        cookie.push_str(&format!("; Max-Age={seconds}"));
    }
    if secure {
        cookie.push_str("; Secure");
    }
    cookie
}

/// The `Set-Cookie` that removes one.
pub fn clearing_cookie(name: &str, secure: bool) -> String {
    format!(
        "{name}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax{}",
        if secure { "; Secure" } else { "" }
    )
}

/// The cookie clearing a run, used once the callback consumed it and again
/// when it is refused.
pub fn clearing_flow_cookie(secure: bool) -> String {
    clearing_cookie(flow_cookie_name(secure), secure)
}

/// The flow cookie's name on this deployment: host-locked over HTTPS, plain
/// on a stand.
pub fn flow_cookie_name(secure: bool) -> &'static str {
    if secure {
        SECURE_FLOW_COOKIE
    } else {
        FLOW_COOKIE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_authorization_url_carries_pkce_and_a_fresh_state() {
        let scopes = ["openid".to_string(), "email".to_string()];
        let run = || {
            begin(
                "https://idp.example.com/authorize?tenant=a",
                "client",
                "https://app.example.com/sso/callback",
                &scopes,
            )
        };
        let first = run();
        let second = run();
        assert_ne!(first.state, second.state, "every run is its own");
        assert_ne!(first.verifier, second.verifier);

        let url = url::Url::parse(&first.url).expect("an absolute URL");
        let pairs: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(pairs.get("tenant").map(String::as_str), Some("a"));
        assert_eq!(pairs.get("response_type").map(String::as_str), Some("code"));
        assert_eq!(pairs.get("client_id").map(String::as_str), Some("client"));
        assert_eq!(
            pairs.get("redirect_uri").map(String::as_str),
            Some("https://app.example.com/sso/callback")
        );
        assert_eq!(pairs.get("scope").map(String::as_str), Some("openid email"));
        assert_eq!(pairs.get("state"), Some(&first.state));
        assert_eq!(
            pairs.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        // The challenge is the verifier's SHA-256, never the verifier itself.
        let expected = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(digest(&SHA256, first.verifier.as_bytes()).as_ref());
        assert_eq!(pairs.get("code_challenge"), Some(&expected));
        assert_ne!(pairs.get("code_challenge"), Some(&first.verifier));
    }

    #[test]
    fn only_a_path_on_this_origin_is_a_redirect_target() {
        assert_eq!(local_redirect(Some("/product")), "/product");
        assert_eq!(local_redirect(Some("/a/b?c=d")), "/a/b?c=d");
        // Everything that leaves this origin falls back to the root.
        assert_eq!(local_redirect(Some("//evil.example")), "/");
        assert_eq!(local_redirect(Some("https://evil.example")), "/");
        assert_eq!(local_redirect(Some("/\\evil.example")), "/");
        assert_eq!(local_redirect(Some("javascript:alert(1)")), "/");
        assert_eq!(local_redirect(None), "/");
        // A browser strips these while parsing, which would turn each of them
        // into `//evil.example`.
        for smuggled in ["/\t/evil.example", "/\n/evil.example", "/\r/evil.example"] {
            assert_eq!(local_redirect(Some(smuggled)), "/", "{smuggled:?}");
        }
        // Too long to travel in the run's cookie.
        assert_eq!(
            local_redirect(Some(&format!("/{}", "a".repeat(MAX_RETURN_PATH)))),
            "/"
        );
        assert_eq!(local_redirect(Some("/a\u{0}b")), "/");
        assert_eq!(local_redirect(Some("/a\u{7f}b")), "/");
    }

    #[test]
    fn a_cookie_is_found_in_whichever_cookie_header_carries_it() {
        let mut headers = axum::http::HeaderMap::new();
        headers.append("cookie", "other=1".parse().expect("a header value"));
        headers.append(
            "cookie",
            "donat_session=abc; another=2"
                .parse()
                .expect("a header value"),
        );
        assert_eq!(
            request_cookie(&headers, "donat_session").as_deref(),
            Some("abc")
        );
        assert_eq!(request_cookie(&headers, "absent"), None);
    }

    fn query(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_callback_is_accepted_only_for_the_run_this_browser_started() {
        let cookie = flow_cookie("STATE", "VERIFIER", "/product", "google", 1_000, false);
        let value = cookie_value(&cookie, flow_cookie_name(false)).expect("the flow cookie parses");

        let ok = verify_callback(
            &query(&[("code", "CODE"), ("state", "STATE")]),
            Some(&value),
            1_010,
        )
        .expect("the state matches the run");
        assert_eq!(ok.code, "CODE");
        assert_eq!(ok.verifier, "VERIFIER");
        assert_eq!(ok.provider, "google");
        assert_eq!(ok.redirect, "/product");

        assert_eq!(
            verify_callback(
                &query(&[("code", "CODE"), ("state", "ANOTHER")]),
                Some(&value),
                1_010
            )
            .unwrap_err(),
            CallbackError::StateMismatch
        );
        assert_eq!(
            verify_callback(&query(&[("code", "CODE"), ("state", "STATE")]), None, 1_010)
                .unwrap_err(),
            CallbackError::NoFlow
        );
        assert_eq!(
            verify_callback(
                &query(&[("code", "CODE"), ("state", "STATE")]),
                Some(&value),
                1_000 + FLOW_TTL_SECONDS + 1
            )
            .unwrap_err(),
            CallbackError::NoFlow,
            "a run the browser abandoned an hour ago is not a sign-in"
        );
        assert_eq!(
            verify_callback(&query(&[("state", "STATE")]), Some(&value), 1_010).unwrap_err(),
            CallbackError::NoCode
        );
    }

    #[test]
    fn a_provider_error_is_reported_as_a_code_and_nothing_else() {
        let error = verify_callback(
            &query(&[("error", "access_denied<script>alert(1)</script>")]),
            None,
            0,
        )
        .unwrap_err();
        assert_eq!(
            error,
            CallbackError::Provider("access_deniedscriptalert1script".to_string())
        );
        assert!(!error.message().contains('<'));
    }

    #[test]
    fn a_flow_cookie_never_leaves_the_origin_that_set_it() {
        let cookie = flow_cookie("s", "v", "/", "generic", 0, true);
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Lax"));
        assert!(cookie.contains("Secure"));
        assert!(cookie.contains(&format!("Max-Age={FLOW_TTL_SECONDS}")));
        // The verifier is the secret half of PKCE; it must never be readable
        // by a script in the page that started the run.
        assert!(!flow_cookie("s", "v", "/", "generic", 0, false).contains("Secure"));
        // Over HTTPS the name itself locks the cookie to this host: a browser
        // refuses a `__Host-` cookie set with a Domain, or by another host.
        assert!(cookie.starts_with("__Host-donat_auth_flow="), "{cookie}");
        assert!(clearing_flow_cookie(true).starts_with("__Host-donat_auth_flow="));
        assert!(flow_cookie("s", "v", "/", "generic", 0, false).starts_with("donat_auth_flow="));
        assert!(clearing_flow_cookie(false).starts_with("donat_auth_flow="));
    }

    #[test]
    fn basic_credentials_are_form_encoded_before_they_are_joined() {
        // RFC 6749 §2.3.1: a secret containing a colon or a space would
        // otherwise decode into the wrong pair at the provider.
        let header = basic_authorization("donat-admin", "a:b c");
        let decoded = String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(header.trim_start_matches("Basic "))
                .expect("base64"),
        )
        .expect("utf-8");
        assert_eq!(decoded, "donat-admin:a%3Ab+c");
    }

    #[test]
    fn the_session_cookie_is_not_reachable_from_a_script() {
        let cookie = session_cookie("donat_session", "T", Some(60), true);
        assert!(cookie.starts_with("donat_session=T;"));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Lax"));
        assert!(cookie.contains("Max-Age=60"));
        assert!(cookie.contains("Secure"));
        assert!(clearing_cookie("donat_session", true).contains("Max-Age=0"));
    }

    #[test]
    fn a_cookie_header_yields_one_value_by_name() {
        let header = "other=1; donat_session=abc; another=2";
        assert_eq!(
            cookie_value(header, "donat_session").as_deref(),
            Some("abc")
        );
        assert_eq!(cookie_value(header, "absent"), None);
    }
}
