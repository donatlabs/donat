//! Metrics and spans pushed to an OpenTelemetry collector over OTLP/HTTP
//! with JSON encoding (ADR operations/013, amending 011).
//!
//! Off unless `DONAT_OTLP_ENDPOINT` names a collector
//! (`http://otel-collector:4318`): the engine posts to `/v1/metrics` and
//! `/v1/traces` under it: the counts every `DONAT_OTLP_INTERVAL_SECONDS` (30
//! by default), the spans every five seconds or as soon as a push's worth is
//! queued, and both once more after the last request of a stop is answered.
//! `DONAT_OTLP_HEADERS` is `name=value,name=value`, percent-decoded, sent with
//! every push; a value may be a secret reference (`vault://…`, `awssm://…`, …), read
//! at start-up as every other credential is, and again with them where
//! `DONAT_SECRETS_REFRESH_SECONDS` asks (ADR operations/014): each push sends
//! the value last read. `DONAT_OTLP_SERVICE_NAME` is the
//! resource's `service.name`, `donat` by default. `DONAT_OTLP_PROPAGATE`
//! (`true` by default) says whether an outbound call made inside a traced
//! request carries its client span's `traceparent` to the callee.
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
pub const PROPAGATE_VARIABLE: &str = "DONAT_OTLP_PROPAGATE";

const DEFAULT_SERVICE_NAME: &str = "donat";
const DEFAULT_INTERVAL_SECONDS: u64 = 30;
/// The most spans one `/v1/traces` push carries. A full push's worth waiting
/// wakes the exporter early.
pub(crate) const SPANS_PER_PUSH: usize = 512;
/// The most pushes one flush sends: what the queue can hold. A flush sends
/// only what was queued when it began, so steady traffic cannot keep it
/// pushing past the next metrics push.
const MAX_PUSHES_PER_FLUSH: usize = trace::QUEUE_CAPACITY / SPANS_PER_PUSH;
/// How long a finished span waits before it is pushed, as the OpenTelemetry
/// batch processor's default schedule delay.
const TRACE_FLUSH: Duration = Duration::from_secs(5);
/// How long one push may take. A collector slower than this is down, as far
/// as the next flush is concerned.
const PUSH_TIMEOUT: Duration = Duration::from_secs(10);

/// What the deployment configured.
#[derive(Clone, PartialEq)]
pub struct OtlpConfig {
    /// The collector's address, with no trailing slash.
    pub endpoint: String,
    /// Header name → value, as configured: a value may still be a secret
    /// reference until [`resolve_headers`] reads it.
    pub headers: Vec<(String, String)>,
    /// Header name → the secret reference its value was read from, for the
    /// headers that were one: what the refresh loop reads again (ADR
    /// operations/014), under the variable [`header_variable`] names.
    pub header_references: BTreeMap<String, String>,
    pub service_name: String,
    pub interval: Duration,
    /// Whether an outbound call carries its client span's `traceparent`.
    pub propagate: bool,
}

/// The name a header's secret reference goes by in a refusal, the refresh
/// loop's log and its counts: `DONAT_OTLP_HEADERS[authorization]`.
pub fn header_variable(header: &str) -> String {
    format!("{HEADERS_VARIABLE}[{header}]")
}

impl OtlpConfig {
    /// What the refresh loop reads again for this exporter: each header's
    /// variable with its reference, and the value read at start-up, which is
    /// the last good one until a pass reads another.
    pub fn refreshable_headers(&self) -> Vec<(String, String, String)> {
        self.headers
            .iter()
            .filter_map(|(name, value)| {
                let reference = self.header_references.get(name)?;
                Some((header_variable(name), reference.clone(), value.clone()))
            })
            .collect()
    }
}

/// Header values may be credentials: they are never printed.
impl std::fmt::Debug for OtlpConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OtlpConfig")
            .field("endpoint", &self.endpoint)
            .field(
                "headers",
                &self
                    .headers
                    .iter()
                    .map(|(name, _)| (name.as_str(), "<redacted>"))
                    .collect::<Vec<_>>(),
            )
            .field("service_name", &self.service_name)
            .field("interval", &self.interval)
            .field("propagate", &self.propagate)
            .finish()
    }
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
    // As the URL standard spells it: scheme and host in lower case, the same
    // address the chart's check accepts in any case.
    Ok(url.as_str().trim_end_matches('/').to_string())
}

/// `name=value,name=value`, or why it is not. A value is percent-decoded, as
/// `OTEL_EXPORTER_OTLP_HEADERS` is (`authorization=Basic%20abc`), so a comma
/// inside one is written `%2C`.
///
/// A refusal names the entry by its position and repeats nothing from it but
/// a header name that parsed: a fragment of a value split at a comma may be
/// part of a credential.
pub fn parse_headers(value: &str) -> Result<Vec<(String, String)>, String> {
    let mut headers = Vec::new();
    for (index, entry) in value.split(',').enumerate() {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let position = index + 1;
        let Some((name, header_value)) = entry.split_once('=') else {
            return Err(format!(
                "{HEADERS_VARIABLE} entry {position} is not name=value; the variable is a comma-separated list, as authorization=Bearer%20abc,x-scope=prod, and a comma inside a value is written %2C"
            ));
        };
        let name = name.trim();
        if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err() {
            return Err(format!(
                "{HEADERS_VARIABLE} entry {position} has no header name before '=' (letters, digits and '-'); a comma inside a value is written %2C"
            ));
        }
        let name = name.to_ascii_lowercase();
        let decoded = percent_encoding::percent_decode_str(header_value.trim())
            .decode_utf8()
            .map_err(|_| {
                format!(
                    "{HEADERS_VARIABLE}: the value of `{name}` is not UTF-8 once percent-decoded"
                )
            })?;
        headers.push((name, decoded.into_owned()));
    }
    Ok(headers)
}

/// Every value in `headers` that cannot be sent as a header, named by its
/// header.
fn unsendable(headers: &[(String, String)]) -> Vec<String> {
    headers
        .iter()
        .filter(|(_, value)| reqwest::header::HeaderValue::from_str(value).is_err())
        .map(|(name, _)| {
            format!(
                "{HEADERS_VARIABLE}: the value of `{name}` cannot be sent as a header (a line break or other control character)"
            )
        })
        .collect()
}

/// Read the configuration from `env`. `None` when no collector is named.
/// Every problem is returned, each a sentence naming its variable.
pub fn config_from(env: &dyn Environment) -> Result<Option<OtlpConfig>, Vec<String>> {
    let Some(endpoint) = env.get(ENDPOINT_VARIABLE).filter(|v| !v.trim().is_empty()) else {
        let stray: Vec<String> = [
            HEADERS_VARIABLE,
            SERVICE_NAME_VARIABLE,
            INTERVAL_VARIABLE,
            PROPAGATE_VARIABLE,
        ]
        .into_iter()
        .filter(|name| env.get(name).is_some())
        .map(|name| {
            format!(
                "{name} is set but {ENDPOINT_VARIABLE} is not: name the collector, or remove {name}"
            )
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
    let propagate = match env.get(PROPAGATE_VARIABLE) {
        None => Some(true),
        Some(value) => match value.trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => {
                problems.push(format!(
                    "{PROPAGATE_VARIABLE} must be true or false (the default is true: an outbound call made inside a traced request carries its traceparent)"
                ));
                None
            }
        },
    };
    match (endpoint, headers, interval, propagate) {
        (Some(endpoint), Some(headers), Some(interval), Some(propagate)) if problems.is_empty() => {
            Ok(Some(OtlpConfig {
                endpoint,
                headers,
                header_references: BTreeMap::new(),
                service_name,
                interval,
                propagate,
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
    // A plain value is checked now, whatever else there is to read: what
    // `validate` passes, `serve` sends.
    let plain: Vec<(String, String)> = config
        .headers
        .iter()
        .filter(|(_, value)| !secrets::is_reference(value))
        .cloned()
        .collect();
    let problems = unsendable(&plain);
    if !problems.is_empty() {
        return Err(problems);
    }
    let references: BTreeMap<String, String> = config
        .headers
        .iter()
        .filter(|(_, value)| secrets::is_reference(value))
        .map(|(name, value)| (header_variable(name), value.clone()))
        .collect();
    if references.is_empty() {
        return Ok(());
    }
    config.header_references = config
        .headers
        .iter()
        .filter(|(_, value)| secrets::is_reference(value))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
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
        if let Some(secret) = resolved.get(&header_variable(name)) {
            *value = secret.clone();
        }
    }
    let problems = unsendable(&config.headers);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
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
    /// The headers read from a secret reference, each with the variable the
    /// refresh loop holds its latest value under: sent with that value when
    /// there is one (ADR operations/014).
    refreshed: Vec<(reqwest::header::HeaderName, String)>,
    /// Variable → the rotation already warned about as unsendable, so a bad
    /// value is said once, not on every push.
    unsendable_warned: std::sync::Mutex<BTreeMap<String, u64>>,
    resource: encode::Resource,
}

impl Exporter {
    pub fn new(config: &OtlpConfig) -> Result<Self, String> {
        let mut headers = reqwest::header::HeaderMap::new();
        let mut refreshed = Vec::new();
        for (name, value) in &config.headers {
            let header = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| format!("{HEADERS_VARIABLE}: `{name}` is not a header name"))?;
            let mut value = reqwest::header::HeaderValue::from_str(value).map_err(|_| {
                format!("{HEADERS_VARIABLE}: the value of `{name}` cannot be sent as a header")
            })?;
            value.set_sensitive(true);
            if config.header_references.contains_key(name) {
                refreshed.push((header.clone(), header_variable(name)));
            }
            headers.insert(header, value);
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
            refreshed,
            unsendable_warned: Default::default(),
            resource: encode::Resource {
                service_name: config.service_name.clone(),
                instance_id: uuid::Uuid::new_v4().to_string(),
            },
        })
    }

    /// The headers one push sends: as read at start-up, with each one read
    /// from a secret reference replaced by the value the refresh loop last
    /// read. A value that cannot be sent as a header is not sent: the value
    /// read at start-up is, and the log says so once per rotation, naming the
    /// header.
    fn headers_now(&self) -> reqwest::header::HeaderMap {
        let mut headers = self.headers.clone();
        let store = secrets::refresh::store();
        for (name, variable) in &self.refreshed {
            let Some(value) = store.get(variable) else {
                continue;
            };
            match reqwest::header::HeaderValue::from_str(&value) {
                Ok(mut value) => {
                    value.set_sensitive(true);
                    headers.insert(name.clone(), value);
                }
                Err(_) => {
                    let version = store.version(variable);
                    let mut warned = self
                        .unsendable_warned
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if warned.insert(variable.clone(), version) != Some(version) {
                        tracing::warn!(target: "donat::otlp", header = %name, "the value read again for this header cannot be sent as one (a line break or other control character); the value read at start-up is sent");
                    }
                }
            }
        }
        headers
    }

    /// POST `body` to `url`; `Err` carries what the log says, never a header.
    async fn post(&self, url: &str, body: &serde_json::Value) -> Result<(), String> {
        let response = self
            .http
            .post(url)
            .headers(self.headers_now())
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

    /// Push everything counted. Never fails: a push that fails is logged and
    /// counted.
    pub async fn export_metrics(&self) {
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
    }

    /// Push the spans queued when the flush began, in pushes of
    /// [`SPANS_PER_PUSH`], stopping early when `stopping` fires between two
    /// of them. Never fails: a push that fails is logged and counted, and its
    /// spans are counted as dropped.
    pub async fn export_spans(&self, stopping: Option<&CancellationToken>) {
        for _ in 0..pushes_for(trace::queued()) {
            if stopping.is_some_and(CancellationToken::is_cancelled) {
                break;
            }
            let spans = trace::take(SPANS_PER_PUSH);
            if spans.is_empty() {
                break;
            }
            let in_flight = InFlight(spans.len() as u64);
            let body = encode::traces_request(&self.resource, &spans);
            match self.post(&self.traces_url, &body).await {
                Ok(()) => in_flight.delivered(),
                Err(reason) => {
                    crate::telemetry::count_export_failure("traces");
                    tracing::warn!(target: "donat::otlp", signal = "traces", spans = spans.len(), %reason, "the OTLP push failed; its spans are dropped");
                    // The collector is down: the rest wait for the next flush
                    // rather than each failing in turn now.
                    break;
                }
            }
        }
    }
}

/// How many pushes a flush of `queued` spans sends.
fn pushes_for(queued: usize) -> usize {
    queued.div_ceil(SPANS_PER_PUSH).min(MAX_PUSHES_PER_FLUSH)
}

/// Spans taken from the queue and not yet delivered: counted as dropped
/// unless [`InFlight::delivered`] says otherwise, so a push that fails, or is
/// abandoned when the stop cuts it off, still shows in the counts.
struct InFlight(u64);

impl InFlight {
    fn delivered(mut self) {
        self.0 = 0;
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        crate::telemetry::count_dropped_spans("export_failed", self.0);
    }
}

/// How much of the drain's `grace` the last push may take: less than all of
/// it, so a collector that accepts and never answers cannot cost a stop the
/// whole grace, and the drain can still say it finished.
fn final_budget(grace: Duration) -> Duration {
    grace.saturating_mul(3) / 4
}

/// Start recording spans and pushing to the collector.
///
/// Spans are pushed every [`TRACE_FLUSH`], or as soon as a full push's worth
/// is queued; the counts every `interval`. The loop waits with
/// [`crate::shutdown::idle`], and a flush in progress is abandoned when the
/// stop begins. Then it waits for `answered` — cancelled when the listener has
/// answered the requests it held — and sends one last batch, so the counts
/// and spans of a draining replica's last requests are kept. That last batch
/// has [`final_budget`] of `grace`: it is one of `workers`, and the drain waits
/// for it.
pub fn spawn(
    exporter: Arc<Exporter>,
    interval: Duration,
    grace: Duration,
    stopping: CancellationToken,
    answered: CancellationToken,
    workers: &TaskTracker,
) {
    trace::enable();
    workers.spawn(async move {
        let mut metrics_due = tokio::time::Instant::now() + interval;
        loop {
            let wait = metrics_due
                .saturating_duration_since(tokio::time::Instant::now())
                .min(TRACE_FLUSH);
            let more = tokio::select! {
                more = crate::shutdown::idle(wait, &stopping) => more,
                () = trace::batch_ready() => !stopping.is_cancelled(),
            };
            if !more {
                break;
            }
            let flushed = async {
                // The counts first: a slow collector and a full queue cannot
                // make them late.
                if tokio::time::Instant::now() >= metrics_due {
                    exporter.export_metrics().await;
                    metrics_due = tokio::time::Instant::now() + interval;
                }
                exporter.export_spans(Some(&stopping)).await;
            };
            tokio::select! {
                () = flushed => {}
                () = stopping.cancelled() => break,
            }
        }
        let budget = final_budget(grace);
        let last = async {
            answered.cancelled().await;
            exporter.export_metrics().await;
            exporter.export_spans(None).await;
        };
        if tokio::time::timeout(budget, last).await.is_err() {
            tracing::warn!(
                target: "donat::otlp",
                budget_seconds = budget.as_secs_f64(),
                "the last OTLP push did not finish within its share of the drain; it is abandoned"
            );
        }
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
    fn a_flush_sends_no_more_than_was_queued_nor_more_than_the_queue_holds() {
        assert_eq!(pushes_for(0), 0);
        assert_eq!(pushes_for(1), 1);
        assert_eq!(pushes_for(SPANS_PER_PUSH), 1);
        assert_eq!(pushes_for(SPANS_PER_PUSH + 1), 2);
        assert_eq!(pushes_for(usize::MAX / 2), MAX_PUSHES_PER_FLUSH);
        assert_eq!(MAX_PUSHES_PER_FLUSH, 8);
    }

    #[test]
    fn the_last_push_has_less_than_the_whole_grace() {
        assert_eq!(
            final_budget(Duration::from_secs(15)),
            Duration::from_millis(11_250)
        );
        assert_eq!(final_budget(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn header_values_are_percent_decoded_and_never_printed() {
        let config = config_from(&env(&[
            (ENDPOINT_VARIABLE, "HTTP://Collector:4318"),
            (
                HEADERS_VARIABLE,
                "Authorization=Basic%20c2VjcmV0,x-list=a%2Cb",
            ),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(config.endpoint, "http://collector:4318");
        assert_eq!(
            config.headers,
            vec![
                ("authorization".to_string(), "Basic c2VjcmV0".to_string()),
                ("x-list".to_string(), "a,b".to_string()),
            ]
        );
        let printed = format!("{config:?}");
        assert!(!printed.contains("c2VjcmV0"), "{printed}");
        assert!(printed.contains("authorization"), "{printed}");
    }

    #[test]
    fn a_value_split_at_a_comma_is_not_echoed() {
        // `Bearer abc,def=ghi` splits into `def` as the second entry's name;
        // `Bearer abc,de f` into a fragment that is no name at all.
        let problems = config_from(&env(&[
            (ENDPOINT_VARIABLE, "http://c:4318"),
            (HEADERS_VARIABLE, "authorization=Bearer abc,secret part=x"),
        ]))
        .unwrap_err();
        assert!(
            problems[0].contains("entry 2 has no header name"),
            "{problems:?}"
        );
        assert!(!problems[0].contains("secret"), "{problems:?}");
    }

    #[tokio::test]
    async fn a_plain_value_that_cannot_be_sent_is_refused_by_validate_too() {
        let problems = problems(&env(&[
            (ENDPOINT_VARIABLE, "http://c:4318"),
            (HEADERS_VARIABLE, "authorization=Bearer%0Aabc"),
        ]))
        .await;
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("`authorization` cannot be sent"),
            "{problems:?}"
        );
        assert!(!problems[0].contains("abc"), "{problems:?}");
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
        assert!(config.propagate, "propagation is on with the push");
    }

    #[test]
    fn propagation_is_switched_off_with_false_and_nothing_else() {
        let read = |value: &'static str| {
            config_from(&env(&[
                (ENDPOINT_VARIABLE, "http://c:4318"),
                (PROPAGATE_VARIABLE, value),
            ]))
        };
        assert!(!read("false").unwrap().unwrap().propagate);
        assert!(read(" true ").unwrap().unwrap().propagate);
        for value in ["", "0", "no", "False", "yes"] {
            let problems = read(value).unwrap_err();
            assert_eq!(problems.len(), 1, "{value:?}: {problems:?}");
            assert!(
                problems[0].starts_with("DONAT_OTLP_PROPAGATE must be true or false"),
                "{problems:?}"
            );
        }
        // Without a collector there is nothing to propagate.
        let problems = config_from(&env(&[(PROPAGATE_VARIABLE, "false")])).unwrap_err();
        assert!(
            problems[0].starts_with("DONAT_OTLP_PROPAGATE is set but DONAT_OTLP_ENDPOINT is not"),
            "{problems:?}"
        );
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
        assert!(problems[0].contains("has no header name"), "{problems:?}");
        assert!(!problems[0].contains("bad name"), "{problems:?}");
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

    /// ADR operations/014: a header read from a secret reference is sent with
    /// the value the refresh loop last read; a plain header never changes,
    /// and a value no header can carry is not sent.
    #[test]
    fn a_push_sends_the_value_last_read_for_a_header_that_was_a_reference() {
        // Named for this test alone: the store is the process's.
        let config = OtlpConfig {
            endpoint: "http://collector:4318".into(),
            headers: vec![
                ("x-rotation-unit-test".into(), "Bearer first".into()),
                ("x-plain".into(), "fixed".into()),
            ],
            header_references: BTreeMap::from([(
                "x-rotation-unit-test".to_string(),
                "vault://secret/otlp#key".to_string(),
            )]),
            service_name: "donat".into(),
            interval: Duration::from_secs(30),
            propagate: true,
        };
        let variable = header_variable("x-rotation-unit-test");
        assert_eq!(
            config.refreshable_headers(),
            [(
                variable.clone(),
                "vault://secret/otlp#key".to_string(),
                "Bearer first".to_string()
            )]
        );
        let exporter = Exporter::new(&config).unwrap();
        let sent = |exporter: &Exporter| {
            let headers = exporter.headers_now();
            (
                headers["x-rotation-unit-test"]
                    .to_str()
                    .unwrap()
                    .to_string(),
                headers["x-plain"].to_str().unwrap().to_string(),
            )
        };
        assert_eq!(sent(&exporter), ("Bearer first".into(), "fixed".into()));

        let store = secrets::refresh::store();
        store.seed(&variable, "Bearer first".into());
        assert!(store.record(&variable, "Bearer second".into(), Some("Bearer first")));
        assert_eq!(sent(&exporter), ("Bearer second".into(), "fixed".into()));
        assert!(exporter.headers_now()["x-rotation-unit-test"].is_sensitive());

        assert!(store.record(&variable, "bad\nvalue".into(), Some("Bearer second")));
        assert_eq!(sent(&exporter), ("Bearer first".into(), "fixed".into()));
    }
}
