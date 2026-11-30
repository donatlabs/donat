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

#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    value: String,
    /// How many times this variable's value changed since start-up.
    version: u64,
}

/// The values the loop read, by variable. Written by the loop alone; read by
/// every use of a credential.
#[derive(Debug, Default)]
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
/// value.
fn apply(
    store: &Store,
    answers: BTreeMap<String, Result<String, String>>,
    environment: impl Fn(&str) -> Option<String>,
) -> Pass {
    let mut pass = Pass::default();
    for (variable, answer) in answers {
        match answer {
            Ok(value) => {
                let before = current_in(store, &variable, &environment);
                if store.record(&variable, value, before.as_deref()) {
                    crate::telemetry::count_secret_rotation(&variable);
                    tracing::info!(target: "donat::secrets", variable = %variable, "a secret reference was read again and its value changed: the next use takes the new value");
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
pub async fn refresh_once(
    env: &dyn Environment,
    store: &Store,
    references: &BTreeMap<String, String>,
) -> Pass {
    let answers = super::resolve_each(env, references).await;
    apply(store, answers, |name| std::env::var(name).ok())
}

/// Start the loop: `references` read again every `interval`, until the
/// deployment stops. The first pass is one interval after start-up, which has
/// just read them. A pass in progress when the stop begins is abandoned: what
/// it had not held yet is read by the next process.
pub fn spawn(
    references: BTreeMap<String, String>,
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
                _ = refresh_once(&ProcessEnvironment, store(), &references) => {}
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
/// URL's `from_env`, file storage's secrets, and a connector instance's
/// `base_url` and OAuth2 client identity. A `DONAT_*` variable a declaration
/// reads where it is used (an action header, a connector's `secret_key`) is
/// not among them.
pub fn read_once_at_start_up(
    references: &BTreeMap<String, String>,
    metadata: &donat_metadata::Metadata,
) -> Vec<String> {
    let mut at_start_up = BTreeSet::new();
    for source in &metadata.sources {
        if let Some(connection_info) = &source.configuration.connection_info
            && let donat_metadata::DatabaseUrl::FromEnv { from_env } = &connection_info.database_url
        {
            at_start_up.insert(from_env.clone());
        }
    }
    if let Ok(storage) = serde_json::to_value(&metadata.storage) {
        variables_named(&storage, &mut at_start_up);
    }
    let mut per_use = BTreeSet::new();
    let mut declared = serde_json::to_value(metadata).unwrap_or_default();
    if let Some(object) = declared.as_object_mut() {
        object.remove("storage");
    }
    for connector in &metadata.connectors {
        if let Some(donat_metadata::ConnectorBaseUrl::FromEnv(reference)) =
            &connector.config.base_url
        {
            at_start_up.insert(reference.value_from_env.clone());
        }
        if let Some(oauth2) = &connector.config.oauth2 {
            at_start_up.insert(oauth2.client_id.value_from_env.clone());
            if let Some(secret) = &oauth2.client_secret {
                at_start_up.insert(secret.value_from_env.clone());
            }
        }
    }
    variables_named(&declared, &mut per_use);
    references
        .keys()
        .filter(|variable| {
            at_start_up.contains(*variable)
                || (variable.starts_with("DONAT_") && !per_use.contains(*variable))
        })
        .cloned()
        .collect()
}

/// Every variable `value` names through a `value_from_env`, `webhook_from_env`
/// or `url_from_env` key, at any depth.
fn variables_named(value: &serde_json::Value, into: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::Object(object) => {
            for (key, value) in object {
                if matches!(
                    key.as_str(),
                    "value_from_env" | "webhook_from_env" | "url_from_env"
                ) && let Some(name) = value.as_str()
                {
                    into.insert(name.to_string());
                } else {
                    variables_named(value, into);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                variables_named(item, into);
            }
        }
        _ => {}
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
        );
        assert_eq!(pass.rotated, ["KEY"]);
        assert_eq!(store.get("KEY").as_deref(), Some("v2"));
        assert_eq!((store.version("KEY"), store.generation()), (1, 1));
        // Read again unchanged: nothing more.
        let pass = apply(
            &store,
            BTreeMap::from([("KEY".to_string(), Ok("v2".to_string()))]),
            environment,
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
        );
        let pass = apply(
            &store,
            BTreeMap::from([
                ("KEY".to_string(), Err("Vault answered 503".to_string())),
                ("OTHER".to_string(), Ok("fresh".to_string())),
            ]),
            none,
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
        );
        assert!(pass.rotated.is_empty());
        let pass = apply(
            &store,
            BTreeMap::from([(
                "DONAT_OTLP_HEADERS[authorization]".to_string(),
                Err("refused".to_string()),
            )]),
            none,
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
        let pass = refresh_once(&Env, &store, &references).await;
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
        let references: BTreeMap<String, String> = [
            "APP_DB_URL",
            "PAY_KEY",
            "DONAT_PAY_KEY",
            "DONAT_AUTH_SESSION_KEY",
            "DONAT_CREDENTIAL_KEY",
        ]
        .into_iter()
        .map(|name| (name.to_string(), "vault://secret/x#k".to_string()))
        .collect();
        assert_eq!(
            read_once_at_start_up(&references, &metadata),
            [
                "APP_DB_URL",
                "DONAT_AUTH_SESSION_KEY",
                "DONAT_CREDENTIAL_KEY"
            ]
        );
    }
}
