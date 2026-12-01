//! Secret references read again while the engine runs (ADR operations/014,
//! amending 012).
//!
//! Off unless `DONAT_SECRETS_REFRESH_SECONDS` is set. Then a drainable loop
//! reads every reference the engine read at start-up again, every that many
//! seconds, with the same sign-in, and keeps what it read in one process-wide
//! [`Store`]. The environment is never written again: it was written once,
//! before the runtime started a thread.
//!
//! A credential read where it is used goes through [`current`]: the value
//! the loop read last, else the environment. So a rotated key reaches the
//! next call that reads it, with no restart — an MCP upstream's header, an
//! action's or a trigger's `value_from_env` header, a connector instance's
//! secrets, an inbound REST endpoint's shared secret, an OTLP header.
//! What the engine consumed once at start-up (a database URL and its pool,
//! the session signing key, `DONAT_CREDENTIAL_KEY`, TLS material, an OAuth2
//! client's identity) still takes a restart; [`read_once_at_start_up`] names
//! those the loop reads to no effect, for the start-up log.
//!
//! A reference that cannot be read keeps its last good value: the warning
//! names the variable and the reason, never a value, and
//! `donat_secret_refresh_failures_total{variable}` counts it. A value that
//! changed counts in `donat_secret_rotations_total{variable}`. Variables are
//! declared by the deployment, so the labels are bounded.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::{Environment, ProcessEnvironment};

/// The variable that turns the loop on, with its interval in seconds.
pub const REFRESH_VARIABLE: &str = "DONAT_SECRETS_REFRESH_SECONDS";

/// The shortest interval the documentation recommends. Shorter is accepted,
/// as every other interval the engine reads is, and is a cost the deployment
/// chooses: a sign-in to each store and a read of each reference per pass.
pub const RECOMMENDED_MINIMUM_SECONDS: u64 = 60;

/// The loop's interval, `None` when it is off, or why `raw` is not one.
pub fn interval(raw: Option<&str>) -> Result<Option<Duration>, String> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    match raw.parse::<u64>() {
        Ok(seconds) if seconds > 0 => Ok(Some(Duration::from_secs(seconds))),
        _ => Err(format!(
            "{REFRESH_VARIABLE} must be a whole number of seconds, 1 or more ({RECOMMENDED_MINIMUM_SECONDS} or more is recommended); unset, secret references are read only at start-up"
        )),
    }
}

/// [`interval`] of the process environment: what `serve` runs with and
/// `validate` refuses.
pub fn interval_from_env() -> Result<Option<Duration>, String> {
    interval(ProcessEnvironment.get(REFRESH_VARIABLE).as_deref())
}

#[derive(Clone, PartialEq, Eq)]
struct Held {
    value: String,
    /// How many times this variable's value changed since start-up.
    version: u64,
}

/// The values the loop read, by variable. Written by the loop alone; read by
/// every use of a credential. Its `Debug` names variables and versions, never
/// a value.
#[derive(Default)]
pub struct Store {
    values: RwLock<BTreeMap<String, Held>>,
    /// How many values changed since start-up, all variables together: a
    /// reader that holds something built from credentials checks this first,
    /// and has nothing to do while it is 0.
    generation: AtomicU64,
}

impl Store {
    /// The value last read for `name`, if the loop read one.
    pub fn get(&self, name: &str) -> Option<String> {
        self.read().get(name).map(|held| held.value.clone())
    }

    /// How many times `name`'s value changed since start-up.
    pub fn version(&self, name: &str) -> u64 {
        self.read().get(name).map_or(0, |held| held.version)
    }

    /// How many values changed since start-up.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Hold `value`, read at start-up, as `name`'s last good value, for a
    /// variable whose value is not in the environment (an OTLP header).
    pub fn seed(&self, name: &str, value: String) {
        self.write()
            .entry(name.to_string())
            .or_insert(Held { value, version: 0 });
    }

    /// Record `value` as just read for `name`, whose value until now was
    /// `before`. Whether it changed. The loop is the only writer outside
    /// tests.
    pub(crate) fn record(&self, name: &str, value: String, before: Option<&str>) -> bool {
        if before == Some(value.as_str()) {
            return false;
        }
        {
            let mut values = self.write();
            let version = values.get(name).map_or(0, |held| held.version) + 1;
            values.insert(name.to_string(), Held { value, version });
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
        true
    }

    /// Let go of `name`: a secret the editors no longer keep. Reads fall
    /// back to the environment.
    pub(crate) fn forget(&self, name: &str) {
        if self.write().remove(name).is_some() {
            self.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, BTreeMap<String, Held>> {
        self.values
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, BTreeMap<String, Held>> {
        self.values
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field(
                "versions",
                &self
                    .read()
                    .iter()
                    .map(|(name, held)| (name.clone(), held.version))
                    .collect::<BTreeMap<_, _>>(),
            )
            .field("generation", &self.generation())
            .finish()
    }
}

/// The process's store.
pub fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(Store::default)
}

/// A credential's value as of now: what the loop last read for `name`, else
/// the environment (written once at start-up with every reference read).
///
/// Every credential read where it is used goes through this, never
/// `std::env::var`: a reader of the environment would keep the start-up value
/// for the life of the process.
pub fn current(name: &str) -> Option<String> {
    current_in(store(), name, |name| std::env::var(name).ok())
}

fn current_in(
    store: &Store,
    name: &str,
    environment: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    store.get(name).or_else(|| environment(name))
}

/// What one pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pass {
    /// Variables whose value changed, now held.
    pub rotated: Vec<String>,
    /// Variables that could not be read, each with why; their last good value
    /// is kept.
    pub failed: Vec<(String, String)>,
}

/// Hold what a pass read. A value that differs from the one held (or, where
/// none is held, from `environment`) is a rotation; a refusal keeps the last
/// good value. Each is logged and counted, naming the variable and never a
/// value. A rotation of a variable in `read_once` is logged as one that takes
/// a restart.
fn apply(
    store: &Store,
    answers: BTreeMap<String, Result<String, String>>,
    environment: impl Fn(&str) -> Option<String>,
    read_once: &BTreeSet<String>,
) -> Pass {
    let mut pass = Pass::default();
    for (variable, answer) in answers {
        match answer {
            Ok(value) => {
                let before = current_in(store, &variable, &environment);
                if store.record(&variable, value, before.as_deref()) {
                    crate::telemetry::count_secret_rotation(&variable);
                    if read_once.contains(&variable) {
                        tracing::warn!(target: "donat::secrets", variable = %variable, "a secret reference was read again and its value changed, but the engine reads it once, at start-up: the change takes a restart");
                    } else {
                        tracing::info!(target: "donat::secrets", variable = %variable, "a secret reference was read again and its value changed: the next use takes the new value");
                    }
                    pass.rotated.push(variable);
                }
            }
            Err(reason) => {
                crate::telemetry::count_secret_refresh_failure(&variable);
                tracing::warn!(target: "donat::secrets", variable = %variable, %reason, "a secret reference could not be read again: the last value read is kept");
                pass.failed.push((variable, reason));
            }
        }
    }
    pass
}

/// Read `references` (variable → reference) again, once, into `store`.
/// `read_once` are those the engine consumed at start-up
/// ([`read_once_at_start_up`]).
pub async fn refresh_once(
    env: &dyn Environment,
    store: &Store,
    references: &BTreeMap<String, String>,
    read_once: &BTreeSet<String>,
) -> Pass {
    let answers = super::resolve_each(env, references).await;
    apply(store, answers, |name| std::env::var(name).ok(), read_once)
}

/// Start the loop: `references` read again every `interval`, until the
/// deployment stops. The first pass is one interval after start-up, which has
/// just read them. A pass in progress when the stop begins is abandoned: what
/// it had not held yet is read by the next process, and a Vault token it had
/// logged in for lives until its TTL.
pub fn spawn(
    references: BTreeMap<String, String>,
    read_once: BTreeSet<String>,
    interval: Duration,
    shutdown: CancellationToken,
    tasks: &TaskTracker,
) {
    // Every series exists from the start, at 0, so the first failure is an
    // increase a rule can see.
    for variable in references.keys() {
        crate::telemetry::register_secret_variable(variable);
    }
    tasks.spawn(async move {
        tracing::info!(
            target: "donat::secrets",
            interval_seconds = interval.as_secs(),
            references = references.len(),
            "re-reading secret references"
        );
        while crate::shutdown::idle(interval, &shutdown).await {
            tokio::select! {
                _ = refresh_once(&ProcessEnvironment, store(), &references, &read_once) => {}
                () = shutdown.cancelled() => break,
            }
        }
        tracing::info!(target: "donat::secrets", "secret references are no longer re-read");
    });
}

/// The variables among `references` whose value the engine consumes once, at
/// start-up, so that reading them again changes nothing until a restart: the
/// engine's own `DONAT_*` settings (database URLs, the session key,
/// `DONAT_CREDENTIAL_KEY`, TLS material, sign-in secrets), every database
/// URL's `from_env` and `getEnvironmentVariable("…")` template, file
/// storage's secrets, a connector instance's `base_url`, and every OAuth2
/// client identity (a connector instance's or an MCP upstream's
/// `oauth2`). A `DONAT_*` variable a declaration reads where it is used (an
/// action header, a connector's `secret_key`) is not among them.
pub fn read_once_at_start_up(
    references: &BTreeMap<String, String>,
    metadata: &donat_metadata::Metadata,
) -> Vec<String> {
    let mut named = Named::default();
    for source in &metadata.sources {
        if let Some(connection_info) = &source.configuration.connection_info
            && let donat_metadata::DatabaseUrl::FromEnv { from_env } = &connection_info.database_url
        {
            named.at_start_up.insert(from_env.clone());
        }
    }
    for connector in &metadata.connectors {
        if let Some(donat_metadata::ConnectorBaseUrl::FromEnv(reference)) =
            &connector.config.base_url
        {
            named.at_start_up.insert(reference.value_from_env.clone());
        }
    }
    let mut declared = serde_json::to_value(metadata).unwrap_or_default();
    if let Some(storage) = declared
        .as_object_mut()
        .and_then(|object| object.remove("storage"))
    {
        named.walk(&storage, true);
    }
    named.walk(&declared, false);
    references
        .keys()
        .filter(|variable| {
            named.at_start_up.contains(*variable)
                || (variable.starts_with("DONAT_") && !named.per_use.contains(*variable))
        })
        .cloned()
        .collect()
}

/// The variables metadata names, sorted by when the engine reads them.
#[derive(Default)]
struct Named {
    per_use: BTreeSet<String>,
    at_start_up: BTreeSet<String>,
}

impl Named {
    /// Every variable `value` names through a `value_from_env`,
    /// `webhook_from_env` or `url_from_env` key, at any depth: read once when
    /// `at_start_up` or under an `oauth2` key (the client identity is resolved
    /// before serving), where it is used otherwise. A
    /// `getEnvironmentVariable("…")` template is resolved into a database URL,
    /// once.
    fn walk(&mut self, value: &serde_json::Value, at_start_up: bool) {
        match value {
            serde_json::Value::Object(object) => {
                for (key, value) in object {
                    if matches!(
                        key.as_str(),
                        "value_from_env" | "webhook_from_env" | "url_from_env"
                    ) && let Some(name) = value.as_str()
                    {
                        let into = if at_start_up {
                            &mut self.at_start_up
                        } else {
                            &mut self.per_use
                        };
                        into.insert(name.to_string());
                    } else {
                        self.walk(value, at_start_up || key == "oauth2");
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    self.walk(item, at_start_up);
                }
            }
            serde_json::Value::String(text) => {
                let mut rest = text.as_str();
                while let Some(start) = rest.find("getEnvironmentVariable(") {
                    rest = &rest[start + "getEnvironmentVariable(".len()..];
                    let Some(end) = rest.find(')') else { break };
                    if let Ok(name) = serde_json::from_str::<String>(rest[..end].trim()) {
                        self.at_start_up.insert(name);
                    }
                    rest = &rest[end..];
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn the_interval_is_off_unset_and_refuses_what_is_not_a_whole_positive_number() {
        assert_eq!(interval(None), Ok(None));
        assert_eq!(interval(Some("  ")), Ok(None));
        assert_eq!(interval(Some("300")), Ok(Some(Duration::from_secs(300))));
        assert_eq!(interval(Some(" 1 ")), Ok(Some(Duration::from_secs(1))));
        for bad in ["0", "-5", "1.5", "5m", "soon"] {
            let refusal = interval(Some(bad)).unwrap_err();
            assert!(refusal.starts_with(REFRESH_VARIABLE), "{refusal}");
            assert!(refusal.contains("1 or more"), "{refusal}");
        }
        // The refusal repeats the rule, not what was given.
        assert!(!interval(Some("soon")).unwrap_err().contains("soon"));
    }

    #[test]
    fn current_is_the_value_read_again_else_the_environment() {
        let store = Store::default();
        let environment = |name: &str| (name == "KEY").then(|| "from-start-up".to_string());
        assert_eq!(
            current_in(&store, "KEY", environment).as_deref(),
            Some("from-start-up")
        );
        assert_eq!(current_in(&store, "OTHER", environment), None);
        assert!(store.record("KEY", "rotated".into(), Some("from-start-up")));
        assert_eq!(
            current_in(&store, "KEY", environment).as_deref(),
            Some("rotated")
        );
    }

    #[test]
    fn a_value_that_did_not_change_is_not_a_rotation() {
        let store = Store::default();
        let environment = |_: &str| Some("same".to_string());
        let pass = apply(
            &store,
            BTreeMap::from([("KEY".to_string(), Ok("same".to_string()))]),
            environment,
            &BTreeSet::new(),
        );
        assert_eq!(pass, Pass::default());
        assert_eq!(store.generation(), 0);
        assert_eq!(store.version("KEY"), 0);
        assert_eq!(store.get("KEY"), None);
    }

    #[test]
    fn a_changed_value_is_held_and_counted_once() {
        let store = Store::default();
        let environment = |_: &str| Some("v1".to_string());
        let pass = apply(
            &store,
            BTreeMap::from([("KEY".to_string(), Ok("v2".to_string()))]),
            environment,
            &BTreeSet::new(),
        );
        assert_eq!(pass.rotated, ["KEY"]);
        assert_eq!(store.get("KEY").as_deref(), Some("v2"));
        assert_eq!((store.version("KEY"), store.generation()), (1, 1));
        // Read again unchanged: nothing more.
        let pass = apply(
            &store,
            BTreeMap::from([("KEY".to_string(), Ok("v2".to_string()))]),
            environment,
            &BTreeSet::new(),
        );
        assert!(pass.rotated.is_empty());
        assert_eq!((store.version("KEY"), store.generation()), (1, 1));
    }

    #[test]
    fn a_reference_that_cannot_be_read_keeps_its_last_good_value() {
        let store = Store::default();
        apply(
            &store,
            BTreeMap::from([("KEY".to_string(), Ok("good".to_string()))]),
            none,
            &BTreeSet::new(),
        );
        let pass = apply(
            &store,
            BTreeMap::from([
                ("KEY".to_string(), Err("Vault answered 503".to_string())),
                ("OTHER".to_string(), Ok("fresh".to_string())),
            ]),
            none,
            &BTreeSet::new(),
        );
        assert_eq!(
            pass.failed,
            [("KEY".to_string(), "Vault answered 503".to_string())]
        );
        assert_eq!(pass.rotated, ["OTHER"]);
        assert_eq!(store.get("KEY").as_deref(), Some("good"));
        assert_eq!(store.get("OTHER").as_deref(), Some("fresh"));
    }

    #[test]
    fn a_seeded_value_is_the_last_good_one_and_not_a_rotation() {
        let store = Store::default();
        store.seed("DONAT_OTLP_HEADERS[authorization]", "Bearer a".into());
        assert_eq!(store.generation(), 0);
        let pass = apply(
            &store,
            BTreeMap::from([(
                "DONAT_OTLP_HEADERS[authorization]".to_string(),
                Ok("Bearer a".to_string()),
            )]),
            none,
            &BTreeSet::new(),
        );
        assert!(pass.rotated.is_empty());
        let pass = apply(
            &store,
            BTreeMap::from([(
                "DONAT_OTLP_HEADERS[authorization]".to_string(),
                Err("refused".to_string()),
            )]),
            none,
            &BTreeSet::new(),
        );
        assert_eq!(pass.failed.len(), 1);
        assert_eq!(
            store.get("DONAT_OTLP_HEADERS[authorization]").as_deref(),
            Some("Bearer a")
        );
    }

    #[tokio::test]
    async fn a_store_that_cannot_be_reached_is_a_failure_of_each_of_its_references() {
        struct Env;
        impl Environment for Env {
            fn get(&self, name: &str) -> Option<String> {
                match name {
                    "VAULT_ADDR" => Some("http://127.0.0.1:1".into()),
                    "VAULT_TOKEN" => Some("t".into()),
                    _ => None,
                }
            }
            fn file(&self, _: &str) -> Option<String> {
                None
            }
        }
        let store = Store::default();
        store.seed("A", "kept-a".into());
        store.seed("B", "kept-b".into());
        let references = BTreeMap::from([
            ("A".to_string(), "vault://secret/x#a".to_string()),
            ("B".to_string(), "vault://secret/x#b".to_string()),
        ]);
        let pass = refresh_once(&Env, &store, &references, &BTreeSet::new()).await;
        assert!(pass.rotated.is_empty());
        assert_eq!(
            pass.failed,
            [
                ("A".to_string(), "Vault could not be reached".to_string()),
                ("B".to_string(), "Vault could not be reached".to_string()),
            ]
        );
        assert_eq!(store.get("A").as_deref(), Some("kept-a"));
        assert_eq!(store.get("B").as_deref(), Some("kept-b"));
    }

    #[test]
    fn what_is_read_once_at_start_up_is_named_and_what_is_read_per_use_is_not() {
        let metadata: donat_metadata::Metadata = serde_json::from_value(serde_json::json!({
            "version": 3,
            "sources": [{
                "name": "default", "kind": "postgres",
                "configuration": { "connection_info": { "database_url": { "from_env": "APP_DB_URL" } } },
                "tables": []
            }],
            "actions": [{
                "name": "pay",
                "definition": {
                    "handler": "http://pay", "kind": "synchronous", "type": "mutation",
                    "headers": [
                        { "name": "x-key", "value_from_env": "PAY_KEY" },
                        { "name": "x-own", "value_from_env": "DONAT_PAY_KEY" }
                    ]
                }
            }]
        }))
        .expect("metadata parses");
        let mut metadata = metadata;
        metadata.mcp = serde_yaml::from_str(
            "\
upstreams:
  - name: jira
    url: https://jira.example.test/mcp
    transport: streamable_http
    credential:
      header: { name: Authorization, scheme: Bearer, value_from_env: JIRA_TOKEN }
  - name: github
    url: https://github.example.test/mcp
    transport: streamable_http
    credential:
      oauth2:
        holder: deployment
        authorization_endpoint: https://github.example.test/authorize
        token_endpoint: https://github.example.test/token
        redirect_uri: https://donat.example.test/callback
        client_id: { value_from_env: GH_CLIENT_ID }
        client_secret: { value_from_env: DONAT_GH_CLIENT_SECRET }
",
        )
        .expect("mcp.yaml parses");
        let references: BTreeMap<String, String> = [
            "APP_DB_URL",
            "PAY_KEY",
            "DONAT_PAY_KEY",
            "DONAT_AUTH_SESSION_KEY",
            "DONAT_CREDENTIAL_KEY",
            "JIRA_TOKEN",
            "GH_CLIENT_ID",
            "DONAT_GH_CLIENT_SECRET",
        ]
        .into_iter()
        .map(|name| (name.to_string(), "vault://secret/x#k".to_string()))
        .collect();
        assert_eq!(
            read_once_at_start_up(&references, &metadata),
            [
                "APP_DB_URL",
                "DONAT_AUTH_SESSION_KEY",
                "DONAT_CREDENTIAL_KEY",
                "DONAT_GH_CLIENT_SECRET",
                "GH_CLIENT_ID",
            ]
        );
    }

    #[test]
    fn a_clickhouse_template_variable_is_read_once() {
        let mut named = Named::default();
        named.walk(
            &serde_json::json!({ "template": "{\"url\": {{getEnvironmentVariable(\"CH_URL\")}}, \"password\": {{ getEnvironmentVariable( \"CH_PASSWORD\" ) }}}" }),
            false,
        );
        assert_eq!(
            named.at_start_up.iter().collect::<Vec<_>>(),
            ["CH_PASSWORD", "CH_URL"]
        );
        assert!(named.per_use.is_empty());
    }
}
