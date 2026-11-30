//! `azkv://` references: a secret of Azure Key Vault (ADR operations/012).
//!
//! A reference is `azkv://<vault-name>/<secret-name>` for the secret's value,
//! or `azkv://<vault-name>/<secret-name>#<key>` for one key of a value that
//! is a JSON object. The latest version is read.
//!
//! The engine signs in to Microsoft Entra ID as an application of the tenant
//! `AZURE_TENANT_ID` with the client id `AZURE_CLIENT_ID`: with a client
//! secret (`AZURE_CLIENT_SECRET`), or — on AKS with workload identity — with
//! the federated token AKS writes to `AZURE_FEDERATED_TOKEN_FILE`. Those are
//! the variables Azure's own SDKs read, and what the workload identity webhook
//! injects. `AZURE_AUTHORITY_HOST` changes the sign-in host (a sovereign
//! cloud); `DONAT_AZURE_KEYVAULT_ENDPOINT` replaces
//! `https://<vault>.vault.azure.net` (a stand).
//!
//! No secret value, client secret or token reaches a log or an error.

use std::time::Duration;

use serde_json::Value as Json;

use super::Environment;

pub const AZURE_SCHEME: &str = "azkv://";

const TENANT_ID: &str = "AZURE_TENANT_ID";
const CLIENT_ID: &str = "AZURE_CLIENT_ID";
const CLIENT_SECRET: &str = "AZURE_CLIENT_SECRET";
const FEDERATED_TOKEN_FILE: &str = "AZURE_FEDERATED_TOKEN_FILE";
const AUTHORITY_HOST: &str = "AZURE_AUTHORITY_HOST";
const KEYVAULT_ENDPOINT: &str = "DONAT_AZURE_KEYVAULT_ENDPOINT";
const DEFAULT_AUTHORITY: &str = "https://login.microsoftonline.com";
const API_VERSION: &str = "7.4";
const TIMEOUT: Duration = Duration::from_secs(10);

/// The variables a sign-in to Entra ID reads: never references themselves.
pub(super) const SIGN_IN_VARIABLES: [&str; 3] = [TENANT_ID, CLIENT_ID, CLIENT_SECRET];

/// A parsed `azkv://` reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AzureReference {
    pub vault: String,
    pub secret: String,
    pub key: Option<String>,
}

/// A vault or secret name as Key Vault allows them: letters, digits and
/// dashes. Anything else would be put into a host name or a path.
fn name_ok(name: &str, max: usize) -> bool {
    !name.is_empty()
        && name.len() <= max
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

pub fn parse_azure(reference: &str) -> Result<AzureReference, String> {
    let rest = reference
        .strip_prefix(AZURE_SCHEME)
        .ok_or_else(|| format!("not an {AZURE_SCHEME} reference"))?;
    let (path, key) = match rest.split_once('#') {
        Some((_, "")) => return Err("the key after '#' is empty".to_string()),
        Some((path, key)) => (path, Some(key.to_string())),
        None => (rest, None),
    };
    let Some((vault, secret)) = path.split_once('/') else {
        return Err("a reference names a vault and a secret: azkv://<vault>/<secret>".to_string());
    };
    if !name_ok(vault, 24) {
        return Err(format!("`{vault}` is not a Key Vault name"));
    }
    if !name_ok(secret, 127) {
        return Err(format!("`{secret}` is not a Key Vault secret name"));
    }
    Ok(AzureReference {
        vault: vault.to_string(),
        secret: secret.to_string(),
        key,
    })
}

/// A Key Vault client signed in for the life of one resolution.
pub(super) struct KeyVault {
    http: reqwest::Client,
    token: String,
    endpoint: Option<String>,
}

impl KeyVault {
    pub(super) async fn sign_in(env: &dyn Environment) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .map_err(|error| format!("the Azure client could not be built: {error}"))?;
        let (Some(tenant), Some(client)) = (env.get(TENANT_ID), env.get(CLIENT_ID)) else {
            return Err(format!(
                "an azkv:// reference needs {TENANT_ID} and {CLIENT_ID}, with {CLIENT_SECRET} or {FEDERATED_TOKEN_FILE}"
            ));
        };
        if !tenant
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '.')
        {
            return Err(format!("{TENANT_ID} is not a tenant id or domain"));
        }
        let mut form = vec![
            ("grant_type", "client_credentials".to_string()),
            ("client_id", client),
            ("scope", "https://vault.azure.net/.default".to_string()),
        ];
        match (env.get(CLIENT_SECRET), env.get(FEDERATED_TOKEN_FILE)) {
            (Some(secret), _) => form.push(("client_secret", secret)),
            (None, Some(file)) => {
                let assertion = env
                    .file(&file)
                    .map(|token| token.trim().to_string())
                    .ok_or_else(|| {
                        format!("an azkv:// reference could not read the token at {FEDERATED_TOKEN_FILE}")
                    })?;
                form.push((
                    "client_assertion_type",
                    "urn:ietf:params:oauth:client-assertion-type:jwt-bearer".to_string(),
                ));
                form.push(("client_assertion", assertion));
            }
            (None, None) => {
                return Err(format!(
                    "an azkv:// reference needs {CLIENT_SECRET} or {FEDERATED_TOKEN_FILE} to sign in"
                ));
            }
        }
        let authority = env
            .get(AUTHORITY_HOST)
            .unwrap_or_else(|| DEFAULT_AUTHORITY.to_string());
        let url = format!(
            "{}/{tenant}/oauth2/v2.0/token",
            authority.trim_end_matches('/')
        );
        let response = http.post(url).form(&form).send().await.map_err(|error| {
            format!(
                "Microsoft Entra ID could not be reached: {}",
                error.without_url()
            )
        })?;
        let status = response.status();
        let answer: Json = response.json().await.unwrap_or(Json::Null);
        if !status.is_success() {
            // The `error` code names the kind; its description may quote the
            // request, so only the code is said.
            let code = answer
                .get("error")
                .and_then(Json::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
            return Err(format!("Microsoft Entra ID refused the sign-in: {code}"));
        }
        let token = answer
            .get("access_token")
            .and_then(Json::as_str)
            .ok_or("Microsoft Entra ID answered without a token")?
            .to_string();
        Ok(Self {
            http,
            token,
            endpoint: env.get(KEYVAULT_ENDPOINT),
        })
    }

    pub(super) async fn read(&self, reference: &AzureReference) -> Result<String, String> {
        let base = match &self.endpoint {
            Some(endpoint) => endpoint.trim_end_matches('/').to_string(),
            None => format!("https://{}.vault.azure.net", reference.vault),
        };
        let url = format!(
            "{base}/secrets/{}?api-version={API_VERSION}",
            reference.secret
        );
        let response = self
            .http
            .get(url)
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|error| {
                format!(
                    "Azure Key Vault could not be reached: {}",
                    error.without_url()
                )
            })?;
        let status = response.status();
        let answer: Json = response.json().await.unwrap_or(Json::Null);
        if !status.is_success() {
            let code = answer
                .pointer("/error/code")
                .and_then(Json::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
            return Err(format!("Azure Key Vault refused: {code}"));
        }
        let value = answer
            .get("value")
            .and_then(Json::as_str)
            .ok_or("the secret has no value")?;
        super::key_of(value, reference.key.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_names_a_vault_a_secret_and_maybe_a_key() {
        assert_eq!(
            parse_azure("azkv://contoso-kv/db-url").unwrap(),
            AzureReference {
                vault: "contoso-kv".into(),
                secret: "db-url".into(),
                key: None
            }
        );
        assert_eq!(
            parse_azure("azkv://kv/app#password")
                .unwrap()
                .key
                .as_deref(),
            Some("password")
        );
        assert!(parse_azure("azkv://kv").is_err());
        assert!(parse_azure("azkv://kv.evil.example/x").is_err());
        assert!(parse_azure("azkv://kv/a/b").is_err());
        assert!(parse_azure("azkv://kv/x#").is_err());
    }
}
