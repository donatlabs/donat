//! Metrics and spans pushed to an OpenTelemetry collector over OTLP/HTTP
//! with JSON encoding (ADR operations/013, amending 011).
//!
//! Off unless `DONAT_OTLP_ENDPOINT` names a collector
//! (`http://otel-collector:4318`): the engine posts to `/v1/metrics` and
//! `/v1/traces` under it, every `DONAT_OTLP_INTERVAL_SECONDS` (30 by
//! default), and once more after the last request of a stop is answered.
//! `DONAT_OTLP_HEADERS` is `name=value,name=value`, sent with every push; a
//! value may be a secret reference (`vault://…`, `awssm://…`, …), read once
//! at start-up as every other credential is. `DONAT_OTLP_SERVICE_NAME` is the
//! resource's `service.name`, `donat` by default.
//!
//! What is pushed is what `/metrics` serves — the same families, names and
//! labels — plus the request spans of [`trace`]. Nothing here can fail a
//! request: a push that fails is a warning in the log and a count in
//! `donat_otlp_export_failures_total{signal}`, and the spans it carried are
//! counted as dropped.
//!
//! The encoding is written out with `serde_json` and sent with `reqwest`, the
//! two the engine already links: ADR 011 turned the `opentelemetry` crates
//! down for their build cost, and five metric families and one span shape do
//! not need them.

pub mod encode;
pub mod trace;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::secrets::{self, Environment};

pub const ENDPOINT_VARIABLE: &str = "DONAT_OTLP_ENDPOINT";
pub const HEADERS_VARIABLE: &str = "DONAT_OTLP_HEADERS";
pub const SERVICE_NAME_VARIABLE: &str = "DONAT_OTLP_SERVICE_NAME";
pub const INTERVAL_VARIABLE: &str = "DONAT_OTLP_INTERVAL_SECONDS";

const DEFAULT_SERVICE_NAME: &str = "donat";
const DEFAULT_INTERVAL_SECONDS: u64 = 30;
/// The most spans one `/v1/traces` push carries; a tick sends as many pushes
/// as the queue holds.
const SPANS_PER_PUSH: usize = 512;
/// How long one push may take. A collector slower than this is down, as far
/// as the next tick is concerned.
const PUSH_TIMEOUT: Duration = Duration::from_secs(10);

/// What the deployment configured.
#[derive(Debug, Clone, PartialEq)]
pub struct OtlpConfig {
    /// The collector's address, with no trailing slash.
    pub endpoint: String,
    /// Header name → value, as configured: a value may still be a secret
    /// reference until [`resolve_headers`] reads it.
    pub headers: Vec<(String, String)>,
    pub service_name: String,
    pub interval: Duration,
}

/// The collector's address, or why `value` is not one.
pub fn parse_endpoint(value: &str) -> Result<String, String> {
    let example = "as http://otel-collector:4318";
    let value = value.trim();
    let url = url::Url::parse(value).map_err(|_| {
        format!("{ENDPOINT_VARIABLE} must be an http:// or https:// address, {example}")
    })?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
        return Err(format!(
            "{ENDPOINT_VARIABLE} must be an http:// or https:// address, {example}"
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!(
            "{ENDPOINT_VARIABLE} must not carry a user or password: put the collector's credential in {HEADERS_VARIABLE}"
        ));
    }
    if url.path() != "/" && !url.path().is_empty() {
        return Err(format!(
            "{ENDPOINT_VARIABLE} names the collector's address without a path, {example}: the engine adds /v1/metrics and /v1/traces itself (the path given was {})",
            url.path()
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(format!(
            "{ENDPOINT_VARIABLE} names the collector's address without a query or fragment, {example}"
        ));
    }
    Ok(value.trim_end_matches('/').to_string())
}

/// `name=value,name=value`, or why it is not. Values are never repeated in a
/// refusal: one may be a credential.
pub fn parse_headers(value: &str) -> Result<Vec<(String, String)>, String> {
    let mut headers = Vec::new();
    for (index, entry) in value.split(',').enumerate() {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((name, header_value)) = entry.split_once('=') else {
            return Err(format!(
                "{HEADERS_VARIABLE} entry {} is not name=value; the variable is a comma-separated list, as authorization=Bearer abc,x-scope=prod",
                index + 1
            ));
        };
        let name = name.trim();
        if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err() {
            return Err(format!(
                "{HEADERS_VARIABLE} entry {} has `{name}` before '=', which is not a header name",
                index + 1
            ));
        }
        headers.push((name.to_ascii_lowercase(), header_value.trim().to_string()));
    }
    Ok(headers)
}

/// Read the configuration from `env`. `None` when no collector is named.
/// Every problem is returned, each a sentence naming its variable.
pub fn config_from(env: &dyn Environment) -> Result<Option<OtlpConfig>, Vec<String>> {
    let Some(endpoint) = env.get(ENDPOINT_VARIABLE).filter(|v| !v.trim().is_empty()) else {
        let stray: Vec<String> = [HEADERS_VARIABLE, SERVICE_NAME_VARIABLE, INTERVAL_VARIABLE]
            .into_iter()
            .filter(|name| env.get(name).is_some())
            .map(|name| {
                format!("{name} is set but {ENDPOINT_VARIABLE} is not: name the collector, or remove {name}")
            })
            .collect();
        return if stray.is_empty() {
            Ok(None)
        } else {
            Err(stray)
        };
    };
    let mut problems = Vec::new();
    let endpoint = parse_endpoint(&endpoint).map_err(|p| problems.push(p)).ok();
    let headers = match env.get(HEADERS_VARIABLE) {
        None => Some(Vec::new()),
        Some(value) => parse_headers(&value).map_err(|p| problems.push(p)).ok(),
    };
    let service_name = env
        .get(SERVICE_NAME_VARIABLE)
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| DEFAULT_SERVICE_NAME.to_string());
    let interval = match env.get(INTERVAL_VARIABLE) {
        None => Some(Duration::from_secs(DEFAULT_INTERVAL_SECONDS)),
        Some(value) => match value.trim().parse::<u64>() {
            Ok(seconds) if seconds > 0 => Some(Duration::from_secs(seconds)),
            _ => {
                problems.push(format!(
                    "{INTERVAL_VARIABLE} must be a whole number of seconds, 1 or more (the default is {DEFAULT_INTERVAL_SECONDS})"
                ));
                None
            }
        },
    };
    match (endpoint, headers, interval) {
        (Some(endpoint), Some(headers), Some(interval)) if problems.is_empty() => {
            Ok(Some(OtlpConfig {
                endpoint,
                headers,
                service_name,
                interval,
            }))
        }
        _ => Err(problems),
    }
}

/// Read every header value that is a secret reference, through the same
/// reader every other credential takes. A refusal names the header, never a
/// value.
pub async fn resolve_headers(
    config: &mut OtlpConfig,
    env: &dyn Environment,
) -> Result<(), Vec<String>> {
    let references: BTreeMap<String, String> = config
        .headers
        .iter()
        .filter(|(_, value)| secrets::is_reference(value))
        .map(|(name, value)| (format!("{HEADERS_VARIABLE}[{name}]"), value.clone()))
        .collect();
    if references.is_empty() {
        return Ok(());
    }
    // A store that cannot be signed in to says so without naming who asked:
    // the refusal names the headers that needed it.
    let named = references.keys().cloned().collect::<Vec<_>>().join(", ");
    let resolved = secrets::resolve(env, &references)
        .await
        .map_err(|problems| {
            problems
                .into_iter()
                .map(|problem| {
                    if problem.contains(HEADERS_VARIABLE) {
                        problem
                    } else {
                        format!("{named}: {problem}")
                    }
                })
                .collect::<Vec<_>>()
        })?;
    for (name, value) in &mut config.headers {
        if let Some(secret) = resolved.get(&format!("{HEADERS_VARIABLE}[{name}]")) {
            *value = secret.clone();
        }
    }
    for (name, value) in &config.headers {
        if reqwest::header::HeaderValue::from_str(value).is_err() {
            return Err(vec![format!(
                "{HEADERS_VARIABLE}: the value of `{name}` cannot be sent as a header (a line break or other control character)"
            )]);
        }
    }
    Ok(())
}

/// What `validate` and the boot refuse: the configuration as `serve` would
/// read it, with every secret reference in a header read.
pub async fn problems(env: &dyn Environment) -> Vec<String> {
    match config_from(env) {
        Err(problems) => problems,
        Ok(None) => Vec::new(),
        Ok(Some(mut config)) => resolve_headers(&mut config, env)
            .await
            .err()
            .unwrap_or_default(),
    }
}

/// The configuration `serve` runs with, headers read, or the sentences that
/// stop the boot.
pub async fn from_env(env: &dyn Environment) -> Result<Option<OtlpConfig>, Vec<String>> {
    let Some(mut config) = config_from(env)? else {
        return Ok(None);
    };
    resolve_headers(&mut config, env).await?;
    Ok(Some(config))
}

/// Pushes to one collector.
pub struct Exporter {
    http: reqwest::Client,
    metrics_url: String,
    traces_url: String,
    headers: reqwest::header::HeaderMap,
    resource: encode::Resource,
}

impl Exporter {
    pub fn new(config: &OtlpConfig) -> Result<Self, String> {
        let mut headers = reqwest::header::HeaderMap::new();
        for (name, value) in &config.headers {
            let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| format!("{HEADERS_VARIABLE}: `{name}` is not a header name"))?;
            let mut value = reqwest::header::HeaderValue::from_str(value).map_err(|_| {
                format!("{HEADERS_VARIABLE}: the value of `{name}` cannot be sent as a header")
            })?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        let http = reqwest::Client::builder()
            .timeout(PUSH_TIMEOUT)
            .build()
            .map_err(|_| "the OTLP client could not be built".to_string())?;
        Ok(Self {
            http,
            metrics_url: format!("{}/v1/metrics", config.endpoint),
            traces_url: format!("{}/v1/traces", config.endpoint),
            headers,
            resource: encode::Resource {
                service_name: config.service_name.clone(),
                instance_id: uuid::Uuid::new_v4().to_string(),
            },
        })
    }

    /// POST `body` to `url`; `Err` carries what the log says, never a header.
    async fn post(&self, url: &str, body: &serde_json::Value) -> Result<(), String> {
        let response = self
            .http
            .post(url)
            .headers(self.headers.clone())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(body).map_err(|error| error.to_string())?)
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    "the collector did not answer in time".to_string()
                } else {
                    "the collector could not be reached".to_string()
                }
            })?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(format!("the collector answered {status}"))
        }
    }

    /// Push everything counted, then every span queued. Never fails: a push
    /// that fails is logged and counted.
    pub async fn export(&self) {
        let registry = crate::telemetry::snapshot();
        let body = encode::metrics_request(
            &self.resource,
            &registry,
            crate::telemetry::started_unix_nano(),
            crate::telemetry::unix_nano_now(),
        );
        if let Err(reason) = self.post(&self.metrics_url, &body).await {
            crate::telemetry::count_export_failure("metrics");
            tracing::warn!(target: "donat::otlp", signal = "metrics", %reason, "the OTLP push failed");
        }
        loop {
            let spans = trace::take(SPANS_PER_PUSH);
            if spans.is_empty() {
                break;
            }
            let body = encode::traces_request(&self.resource, &spans);
            if let Err(reason) = self.post(&self.traces_url, &body).await {
                crate::telemetry::count_export_failure("traces");
                crate::telemetry::count_dropped_spans("export_failed", spans.len() as u64);
                tracing::warn!(target: "donat::otlp", signal = "traces", spans = spans.len(), %reason, "the OTLP push failed; its spans are dropped");
                // The collector is down: the rest wait for the next tick
                // rather than each failing in turn now.
                break;
            }
            if spans.len() < SPANS_PER_PUSH {
                break;
            }
        }
    }
}

/// Start recording spans and pushing to the collector.
///
/// The loop waits with [`crate::shutdown::idle`], so a stop does not wait out
/// an interval. Once the stop begins it waits for `answered` — cancelled when
/// the listener has answered the requests it held — and sends one last batch,
/// so the spans and counts of a draining replica's last requests are kept.
/// It is one of `workers`, so the drain's grace bounds it.
pub fn spawn(
    exporter: Arc<Exporter>,
    interval: Duration,
    stopping: CancellationToken,
    answered: CancellationToken,
    workers: &TaskTracker,
) {
    trace::enable();
    workers.spawn(async move {
        while crate::shutdown::idle(interval, &stopping).await {
            exporter.export().await;
        }
        answered.cancelled().await;
        exporter.export().await;
        tracing::info!(target: "donat::otlp", "OTLP exporter stopped");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env(BTreeMap<&'static str, &'static str>);

    impl Environment for Env {
        fn get(&self, name: &str) -> Option<String> {
            self.0.get(name).map(|value| value.to_string())
        }
        fn file(&self, _: &str) -> Option<String> {
            None
        }
    }

    fn env(pairs: &[(&'static str, &'static str)]) -> Env {
        Env(pairs.iter().copied().collect())
    }

    #[test]
    fn unset_is_off() {
        assert_eq!(config_from(&env(&[])), Ok(None));
    }

    #[test]
    fn a_collector_with_defaults() {
        let config = config_from(&env(&[(ENDPOINT_VARIABLE, "http://otel-collector:4318/")]))
            .unwrap()
            .unwrap();
        assert_eq!(config.endpoint, "http://otel-collector:4318");
        assert_eq!(config.service_name, "donat");
        assert_eq!(config.interval, Duration::from_secs(30));
        assert!(config.headers.is_empty());
    }

    #[test]
    fn every_setting_is_read() {
        let config = config_from(&env(&[
            (ENDPOINT_VARIABLE, "https://otlp.example.com"),
            (
                HEADERS_VARIABLE,
                "Authorization=Bearer abc==, x-scope = prod ,",
            ),
            (SERVICE_NAME_VARIABLE, "shop-api"),
            (INTERVAL_VARIABLE, "5"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(
            config.headers,
            vec![
                ("authorization".to_string(), "Bearer abc==".to_string()),
                ("x-scope".to_string(), "prod".to_string()),
            ]
        );
        assert_eq!(config.service_name, "shop-api");
        assert_eq!(config.interval, Duration::from_secs(5));
    }

    #[test]
    fn a_malformed_endpoint_is_refused_with_a_sentence() {
        for (value, words) in [
            ("otel-collector:4318", "http:// or https://"),
            ("grpc://otel-collector:4317", "http:// or https://"),
            ("http://otel-collector:4318/v1/traces", "without a path"),
            (
                "http://otel-collector:4318/otlp",
                "the path given was /otlp",
            ),
            ("http://otel-collector:4318?x=1", "without a query"),
            (
                "http://user:pw@otel-collector:4318",
                "must not carry a user",
            ),
        ] {
            let problems = config_from(&env(&[(ENDPOINT_VARIABLE, value)])).unwrap_err();
            assert_eq!(problems.len(), 1, "{value}: {problems:?}");
            assert!(problems[0].starts_with(ENDPOINT_VARIABLE), "{problems:?}");
            assert!(problems[0].contains(words), "{value}: {problems:?}");
            assert!(!problems[0].contains("pw"), "{problems:?}");
        }
    }

    #[test]
    fn malformed_headers_and_interval_are_refused_without_their_values() {
        let problems = config_from(&env(&[
            (ENDPOINT_VARIABLE, "http://c:4318"),
            (HEADERS_VARIABLE, "authorization=ok,just-a-secret-value"),
            (INTERVAL_VARIABLE, "0"),
        ]))
        .unwrap_err();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("entry 2 is not name=value"));
        assert!(!problems[0].contains("just-a-secret-value"));
        assert!(problems[1].starts_with(INTERVAL_VARIABLE));
        let problems = config_from(&env(&[
            (ENDPOINT_VARIABLE, "http://c:4318"),
            (HEADERS_VARIABLE, "bad name=x"),
        ]))
        .unwrap_err();
        assert!(problems[0].contains("not a header name"), "{problems:?}");
    }

    #[test]
    fn settings_without_a_collector_are_refused() {
        let problems = config_from(&env(&[(HEADERS_VARIABLE, "a=b")])).unwrap_err();
        assert!(
            problems[0].contains("DONAT_OTLP_ENDPOINT is not"),
            "{problems:?}"
        );
    }

    #[tokio::test]
    async fn a_header_reference_that_cannot_be_read_names_the_header() {
        let problems = problems(&env(&[
            (ENDPOINT_VARIABLE, "http://c:4318"),
            (HEADERS_VARIABLE, "authorization=vault://secret/otel#token"),
        ]))
        .await;
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("DONAT_OTLP_HEADERS[authorization]"),
            "{problems:?}"
        );
    }

    #[tokio::test]
    async fn plain_headers_need_no_store() {
        let mut config = config_from(&env(&[
            (ENDPOINT_VARIABLE, "http://c:4318"),
            (HEADERS_VARIABLE, "authorization=Bearer abc"),
        ]))
        .unwrap()
        .unwrap();
        resolve_headers(&mut config, &env(&[])).await.unwrap();
        assert_eq!(config.headers[0].1, "Bearer abc");
        assert!(Exporter::new(&config).is_ok());
    }
}
