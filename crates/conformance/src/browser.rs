//! A browser, as far as a sign-in needs one.
//!
//! The login suites drive redirects by hand — every hop is asserted, because
//! the point of those cases is what each hop carries — and they need the same
//! few things to do it: a client that never follows a redirect, the cookies a
//! response set, and where it pointed.

use std::collections::HashMap;

/// A client that never follows a redirect.
pub fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("a non-redirecting client")
}

/// The query of a URL, undecoded.
pub fn query_of(url: &str) -> HashMap<String, String> {
    url.split_once('?')
        .map(|(_, query)| {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// The whole `Set-Cookie` line a response carries for `name`.
pub fn set_cookie(response: &reqwest::blocking::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(&format!("{name}=")))
        .map(str::to_string)
}

/// The `name=value` pair of a cookie a response set, as a browser would send
/// it back.
pub fn cookie_pair(response: &reqwest::blocking::Response, name: &str) -> Option<String> {
    set_cookie(response, name)
        .and_then(|line| line.split(';').next().map(str::to_string))
        .filter(|pair| !pair.ends_with('='))
}

/// Where a response points.
pub fn location(response: &reqwest::blocking::Response) -> String {
    response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .expect("a location")
        .to_string()
}
