//! Credentials read from a secret store at start-up (ADR operations/012).
//!
//! Every credential a deployment declares is named by an environment variable
//! (`from_env`, `value_from_env`, `DONAT_DATABASE_URL`, …). Where that
//! variable's value is a secret reference rather than the secret, the engine
//! reads the secret once, at start-up, before anything else reads the
//! environment — so every declaration keeps working unchanged, and `donat
//! validate` refuses a reference that cannot be read, naming the variable.
//!
//! A reference is `vault://<mount>/<path>#<key>`: the key `<key>` of the
//! HashiCorp Vault KV v2 secret `<path>` under the mount `<mount>`. The
//! engine signs in to Vault with `VAULT_TOKEN`, with AppRole
//! (`DONAT_VAULT_APPROLE_ROLE_ID`, `DONAT_VAULT_APPROLE_SECRET_ID`), or as
//! its Kubernetes service account (`DONAT_VAULT_KUBERNETES_ROLE`), at
//! `VAULT_ADDR`, in `VAULT_NAMESPACE` when set.
//!
//! A reference may also be `awssm://<secret-id>[#<key>]` (AWS Secrets
//! Manager, see [`aws`]), `azkv://<vault>/<secret>[#<key>]` (Azure Key Vault,
//! see [`azure`]) or `gcpsm://projects/<p>/secrets/<s>[/versions/<v>][#<key>]`
//! (Google Secret Manager, see [`gcp`]).
//!
//! No secret value is ever logged or put in an error: a refusal names the
//! variable and the reference, which are configuration, not secrets.
//!
//! The URL layout, the namespace header and the AppRole login follow the
//! reference listed in `THIRD_PARTY_NOTICES.md`.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Value as Json, json};

/// The scheme of a Vault reference.
pub const VAULT_SCHEME: &str = "vault://";

mod aws;
mod azure;
mod gcp;
pub mod refresh;
pub use aws::{AWS_SCHEME, AwsReference, parse_aws};
pub use azure::{AZURE_SCHEME, AzureReference, parse_azure};
pub use gcp::{GCP_SCHEME, GcpReference, parse_gcp};
pub use refresh::current;

/// Whether `value` is a secret reference of any store.
pub fn is_reference(value: &str) -> bool {
    [VAULT_SCHEME, AWS_SCHEME, AZURE_SCHEME, GCP_SCHEME]
        .iter()
        .any(|scheme| value.starts_with(scheme))
}

/// A secret's value, or one key of it when the value is a JSON object.
fn key_of(value: &str, key: Option<&str>) -> Result<String, String> {
    let Some(key) = key else {
        return Ok(value.to_string());
    };
    let object: serde_json::Value = serde_json::from_str(value)
        .map_err(|_| format!("the secret is not a JSON object, so it has no key `{key}`"))?;
    match object.get(key) {
        Some(serde_json::Value::String(value)) => Ok(value.clone()),
        Some(serde_json::Value::Number(number)) => Ok(number.to_string()),
        Some(serde_json::Value::Bool(flag)) => Ok(flag.to_string()),
        Some(_) => Err(format!("the key `{key}` is not a string")),
        None => Err(format!("the secret has no key `{key}`")),
    }
}

const VAULT_ADDR: &str = "VAULT_ADDR";
const VAULT_TOKEN: &str = "VAULT_TOKEN";
const VAULT_NAMESPACE: &str = "VAULT_NAMESPACE";
const APPROLE_ROLE_ID: &str = "DONAT_VAULT_APPROLE_ROLE_ID";
const APPROLE_SECRET_ID: &str = "DONAT_VAULT_APPROLE_SECRET_ID";
const APPROLE_MOUNT: &str = "DONAT_VAULT_APPROLE_MOUNT";
const KUBERNETES_ROLE: &str = "DONAT_VAULT_KUBERNETES_ROLE";
const KUBERNETES_MOUNT: &str = "DONAT_VAULT_KUBERNETES_MOUNT";
const KUBERNETES_TOKEN_FILE: &str = "DONAT_VAULT_KUBERNETES_TOKEN_FILE";
const DEFAULT_KUBERNETES_TOKEN_FILE: &str = "/var/run/secrets/kubernetes.io/serviceaccount/token";
const TIMEOUT: Duration = Duration::from_secs(10);

/// One `vault://` reference, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultReference {
    pub mount: String,
    pub path: String,
    pub key: String,
}

/// A reference's parts, or why it is not one.
pub fn parse_vault(reference: &str) -> Result<VaultReference, String> {
    let rest = reference
        .strip_prefix(VAULT_SCHEME)
        .ok_or_else(|| format!("a Vault reference starts with {VAULT_SCHEME}"))?;
    let (location, key) = rest.split_once('#').ok_or(
        "a Vault reference names the key to read after '#', as vault://secret/donat#database_url",
    )?;
    let (mount, path) = location.split_once('/').ok_or(
        "a Vault reference names a mount and a path, as vault://secret/donat#database_url",
    )?;
    let segment_ok = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    if !segment_ok(mount)
        || !path.split('/').all(segment_ok)
        || key.is_empty()
        || key.chars().any(char::is_control)
    {
        return Err("a Vault reference's mount and path are letters, digits, '-', '_' and '.' segments, and its key is not empty".to_string());
    }
    Ok(VaultReference {
        mount: mount.to_string(),
        path: path.to_string(),
        key: key.to_string(),
    })
}

/// Where the KV v2 secret of `reference` is read: the namespace travels in a
/// header, so the URL is the address, the mount, `data`, and the path.
pub fn vault_url(addr: &str, reference: &VaultReference) -> String {
    format!(
        "{}/v1/{}/data/{}",
        addr.trim_end_matches('/'),
        reference.mount,
        reference.path
    )
}

/// What the engine reads its configuration from: the process environment, or
/// a stand-in in a test. Shared with the refresh loop's task, so it is `Sync`.
pub trait Environment: Send + Sync {
    fn get(&self, name: &str) -> Option<String>;
    fn file(&self, path: &str) -> Option<String>;
}

/// The process environment.
pub struct ProcessEnvironment;

impl Environment for ProcessEnvironment {
    fn get(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    }
    fn file(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }
}

/// The environment variables whose values are secret references, by name.
pub fn references<'a>(
    vars: impl IntoIterator<Item = (String, String)> + 'a,
) -> BTreeMap<String, String> {
    vars.into_iter()
        .filter(|(_, value)| is_reference(value))
        .collect()
}

/// A Vault client signed in for the life of one resolution.
struct Vault {
    http: reqwest::Client,
    addr: String,
    namespace: Option<String>,
    token: String,
    /// Whether `token` is one the engine logged in for, and so its own to
    /// revoke; a `VAULT_TOKEN` given to it is not.
    logged_in: bool,
}

impl Vault {
    async fn sign_in(env: &dyn Environment) -> Result<Self, String> {
        let addr = env
            .get(VAULT_ADDR)
            .ok_or_else(|| format!("a vault:// reference needs {VAULT_ADDR}"))?;
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .map_err(|_| "the Vault client could not be built".to_string())?;
        let namespace = env.get(VAULT_NAMESPACE);
        let mut vault = Self {
            http,
            addr: addr.trim_end_matches('/').to_string(),
            namespace,
            token: String::new(),
            logged_in: true,
        };
        vault.token = if let Some(token) = env.get(VAULT_TOKEN) {
            vault.logged_in = false;
            token
        } else if let (Some(role_id), Some(secret_id)) =
            (env.get(APPROLE_ROLE_ID), env.get(APPROLE_SECRET_ID))
        {
            let mount = env
                .get(APPROLE_MOUNT)
                .unwrap_or_else(|| "approle".to_string());
            vault
                .login(
                    &mount,
                    json!({ "role_id": role_id, "secret_id": secret_id }),
                    "AppRole",
                )
                .await?
        } else if let Some(role) = env.get(KUBERNETES_ROLE) {
            let file = env
                .get(KUBERNETES_TOKEN_FILE)
                .unwrap_or_else(|| DEFAULT_KUBERNETES_TOKEN_FILE.to_string());
            let jwt = env.file(&file).ok_or_else(|| {
                format!("the Kubernetes service account token at {file} could not be read")
            })?;
            let mount = env
                .get(KUBERNETES_MOUNT)
                .unwrap_or_else(|| "kubernetes".to_string());
            vault
                .login(
                    &mount,
                    json!({ "role": role, "jwt": jwt.trim() }),
                    "Kubernetes",
                )
                .await?
        } else {
            return Err(format!(
                "a vault:// reference needs a way to sign in to Vault: {VAULT_TOKEN}, {APPROLE_ROLE_ID} and {APPROLE_SECRET_ID}, or {KUBERNETES_ROLE}"
            ));
        };
        Ok(vault)
    }

    fn request(&self, method: reqwest::Method, url: &str) -> reqwest::RequestBuilder {
        let mut request = self.http.request(method, url);
        if let Some(namespace) = &self.namespace {
            request = request.header("X-Vault-Namespace", namespace);
        }
        request
    }

    /// Sign in at `/v1/auth/<mount>/login` and return the client token.
    async fn login(&self, mount: &str, body: Json, method: &str) -> Result<String, String> {
        let url = format!("{}/v1/auth/{mount}/login", self.addr);
        let response = self
            .request(reqwest::Method::POST, &url)
            .json(&body)
            .send()
            .await
            .map_err(|_| format!("Vault could not be reached to sign in with {method}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("Vault refused the {method} sign-in ({status})"));
        }
        let body: Json = response
            .json()
            .await
            .map_err(|_| format!("Vault's {method} sign-in answer is not JSON"))?;
        body.pointer("/auth/client_token")
            .and_then(Json::as_str)
            .filter(|token| !token.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("Vault's {method} sign-in answer carries no client token"))
    }

    /// Revoke the token this client logged in for, if it did. Best effort: a
    /// batch token cannot be revoked and simply expires, and a store that
    /// cannot be reached now lets the token expire on its own.
    async fn sign_out(&self) {
        if !self.logged_in {
            return;
        }
        let url = format!("{}/v1/auth/token/revoke-self", self.addr);
        let _ = self
            .request(reqwest::Method::POST, &url)
            .header("X-Vault-Token", &self.token)
            .send()
            .await;
    }

    /// Read `reference`'s key.
    async fn read(&self, reference: &VaultReference) -> Result<String, String> {
        let url = vault_url(&self.addr, reference);
        let response = self
            .request(reqwest::Method::GET, &url)
            .header("X-Vault-Token", &self.token)
            .send()
            .await
            .map_err(|_| "Vault could not be reached".to_string())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("Vault answered {status}"));
        }
        let body: Json = response
            .json()
            .await
            .map_err(|_| "Vault's answer is not JSON".to_string())?;
        match body
            .pointer("/data/data")
            .and_then(|data| data.get(&reference.key))
        {
            Some(Json::String(value)) => Ok(value.clone()),
            Some(Json::Number(number)) => Ok(number.to_string()),
            Some(Json::Bool(flag)) => Ok(flag.to_string()),
            Some(_) => Err(format!("the key `{}` is not a string", reference.key)),
            None => Err(format!("the secret has no key `{}`", reference.key)),
        }
    }
}

/// One reference, parsed by its scheme.
enum Parsed {
    Vault(VaultReference),
    Aws(AwsReference),
    Azure(AzureReference),
    Gcp(GcpReference),
}

fn parse(reference: &str) -> Result<Parsed, String> {
    if reference.starts_with(AWS_SCHEME) {
        parse_aws(reference).map(Parsed::Aws)
    } else if reference.starts_with(AZURE_SCHEME) {
        parse_azure(reference).map(Parsed::Azure)
    } else if reference.starts_with(GCP_SCHEME) {
        parse_gcp(reference).map(Parsed::Gcp)
    } else {
        parse_vault(reference).map(Parsed::Vault)
    }
}

/// The stores one pass signed in to, each only when a reference needs it,
/// with why one could not be signed in to.
#[derive(Default)]
struct Stores {
    vault: Option<Result<Vault, String>>,
    aws: Option<Result<aws::SecretsManager, String>>,
    azure: Option<Result<azure::KeyVault, String>>,
    gcp: Option<Result<gcp::SecretManager, String>>,
}

impl Stores {
    /// Sign in to every store `parsed` names. With `stop_at_refusal`, the
    /// first store that refuses ends the sign-ins, as start-up wants.
    async fn sign_in(env: &dyn Environment, parsed: &[&Parsed], stop_at_refusal: bool) -> Self {
        let needs = |kind: fn(&Parsed) -> bool| parsed.iter().any(|parsed| kind(parsed));
        let mut stores = Self::default();
        if needs(|parsed| matches!(parsed, Parsed::Vault(_))) {
            stores.vault = Some(Vault::sign_in(env).await);
        }
        if stop_at_refusal && stores.refusal().is_some() {
            return stores;
        }
        if needs(|parsed| matches!(parsed, Parsed::Aws(_))) {
            stores.aws = Some(aws::SecretsManager::sign_in(env).await);
        }
        if stop_at_refusal && stores.refusal().is_some() {
            return stores;
        }
        if needs(|parsed| matches!(parsed, Parsed::Azure(_))) {
            stores.azure = Some(azure::KeyVault::sign_in(env).await);
        }
        if stop_at_refusal && stores.refusal().is_some() {
            return stores;
        }
        if needs(|parsed| matches!(parsed, Parsed::Gcp(_))) {
            stores.gcp = Some(gcp::SecretManager::sign_in(env).await);
        }
        stores
    }

    /// Why the first store that refused did, in the order they are signed in
    /// to.
    fn refusal(&self) -> Option<String> {
        fn reason<T>(store: &Option<Result<T, String>>) -> Option<String> {
            match store {
                Some(Err(reason)) => Some(reason.clone()),
                _ => None,
            }
        }
        reason(&self.vault)
            .or_else(|| reason(&self.aws))
            .or_else(|| reason(&self.azure))
            .or_else(|| reason(&self.gcp))
    }

    /// Read one reference from the store it names.
    async fn read(&self, parsed: &Parsed) -> Result<String, String> {
        fn signed_in<T>(store: &Option<Result<T, String>>) -> Result<&T, String> {
            match store {
                Some(Ok(store)) => Ok(store),
                Some(Err(reason)) => Err(reason.clone()),
                None => Err("no store was signed in to".to_string()),
            }
        }
        let read = match parsed {
            Parsed::Vault(reference) => signed_in(&self.vault)?.read(reference).await,
            Parsed::Aws(reference) => signed_in(&self.aws)?.read(reference).await,
            Parsed::Azure(reference) => signed_in(&self.azure)?.read(reference).await,
            Parsed::Gcp(reference) => signed_in(&self.gcp)?.read(reference).await,
        };
        // An environment variable cannot hold a NUL, and writing one would
        // print the value: refuse it here, naming only the variable.
        read.and_then(|value| {
            if value.contains('\0') {
                Err(
                    "the secret holds a NUL character, which an environment variable cannot"
                        .to_string(),
                )
            } else {
                Ok(value)
            }
        })
    }

    /// Give back what signing in took where the store keeps it: a Vault token
    /// the engine logged in for. A pass that runs every few minutes would
    /// otherwise leave a live token behind each time.
    async fn sign_out(&self) {
        if let Some(Ok(vault)) = &self.vault {
            vault.sign_out().await;
        }
    }
}

/// Read every reference in `references` (variable → reference) and return
/// the secrets by variable, or every variable that could not be read, each
/// with its reason. Nothing is read when there is no reference.
pub async fn resolve(
    env: &dyn Environment,
    references: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, Vec<String>> {
    if references.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut problems = Vec::new();
    let mut parsed = Vec::new();
    for (variable, reference) in references {
        match parse(reference) {
            Ok(parsed_ref) => parsed.push((variable, reference, parsed_ref)),
            Err(reason) => problems.push(format!("{variable} ({reference}): {reason}")),
        }
    }
    // A store's own credentials are given directly: one that is itself a
    // reference would be sent to the store as its own text.
    for name in [VAULT_TOKEN, APPROLE_ROLE_ID, APPROLE_SECRET_ID]
        .into_iter()
        .chain(aws::SIGN_IN_VARIABLES)
        .chain(azure::SIGN_IN_VARIABLES)
    {
        if let Some(value) = env.get(name)
            && is_reference(&value)
        {
            problems.push(format!(
                "{name} is itself a secret reference: a secret store's own credentials are given directly"
            ));
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let needed: Vec<&Parsed> = parsed.iter().map(|(_, _, parsed)| parsed).collect();
    let stores = Stores::sign_in(env, &needed, true).await;
    if let Some(reason) = stores.refusal() {
        return Err(vec![reason]);
    }
    let mut resolved = BTreeMap::new();
    for (variable, reference, parsed_ref) in &parsed {
        match stores.read(parsed_ref).await {
            Ok(value) => {
                resolved.insert((*variable).clone(), value);
            }
            Err(reason) => problems.push(format!("{variable} ({reference}): {reason}")),
        }
    }
    if problems.is_empty() {
        Ok(resolved)
    } else {
        Err(problems)
    }
}

/// Read every reference in `references` again, each on its own: what one
/// variable could not be read is that variable's answer, and the others are
/// still read. A store that refuses the sign-in is the answer of every
/// reference it holds. [`refresh`] keeps the last good value of a variable
/// whose answer is a refusal; a refusal names no value.
///
/// A Vault token the pass logged in for is revoked when the pass ends.
pub async fn resolve_each(
    env: &dyn Environment,
    references: &BTreeMap<String, String>,
) -> BTreeMap<String, Result<String, String>> {
    let mut answers = BTreeMap::new();
    let mut parsed = Vec::new();
    for (variable, reference) in references {
        match parse(reference) {
            Ok(parsed_ref) => parsed.push((variable, parsed_ref)),
            Err(reason) => {
                answers.insert(variable.clone(), Err(reason));
            }
        }
    }
    if parsed.is_empty() {
        return answers;
    }
    let needed: Vec<&Parsed> = parsed.iter().map(|(_, parsed)| parsed).collect();
    let stores = Stores::sign_in(env, &needed, false).await;
    for (variable, parsed_ref) in &parsed {
        answers.insert((*variable).clone(), stores.read(parsed_ref).await);
    }
    stores.sign_out().await;
    answers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_names_a_mount_a_path_and_a_key() {
        assert_eq!(
            parse_vault("vault://secret/donat/prod#database_url").unwrap(),
            VaultReference {
                mount: "secret".into(),
                path: "donat/prod".into(),
                key: "database_url".into()
            }
        );
        assert!(
            parse_vault("vault://secret/donat")
                .unwrap_err()
                .contains("after '#'")
        );
        assert!(
            parse_vault("vault://secret#k")
                .unwrap_err()
                .contains("mount and a path")
        );
        assert!(parse_vault("vault://secret/../sys#k").is_err());
        assert!(parse_vault("vault://secret/a b#k").is_err());
        assert!(parse_vault("vault://secret/a#").is_err());
    }

    #[test]
    fn the_url_puts_data_after_the_mount() {
        let reference = parse_vault("vault://kv/app/db#url").unwrap();
        assert_eq!(
            vault_url("http://vault:8200/", &reference),
            "http://vault:8200/v1/kv/data/app/db"
        );
    }

    struct Env(Vec<(&'static str, &'static str)>);
    impl Environment for Env {
        fn get(&self, name: &str) -> Option<String> {
            self.0
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.to_string())
        }
        fn file(&self, _: &str) -> Option<String> {
            None
        }
    }

    #[tokio::test]
    async fn a_stores_own_credentials_are_never_references() {
        let env = Env(vec![
            ("VAULT_ADDR", "http://127.0.0.1:1"),
            ("VAULT_TOKEN", "awssm://ops/vault#token"),
        ]);
        let references = BTreeMap::from([(
            "DONAT_DATABASE_URL".to_string(),
            "vault://secret/donat#url".to_string(),
        )]);
        let problems = resolve(&env, &references).await.unwrap_err();
        assert_eq!(
            problems,
            vec!["VAULT_TOKEN is itself a secret reference: a secret store's own credentials are given directly".to_string()]
        );
    }

    #[test]
    fn only_values_that_are_references_are_picked() {
        let found = references(vec![
            ("A".to_string(), "vault://secret/x#k".to_string()),
            ("B".to_string(), "postgres://plain".to_string()),
        ]);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["A"]);
    }
}
