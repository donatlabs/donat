//! `gcpsm://` references: a secret of Google Cloud Secret Manager (ADR
//! operations/012).
//!
//! A reference is `gcpsm://projects/<project>/secrets/<secret>` for the
//! latest version, `…/versions/<version>` for one version, and either may end
//! in `#<key>` for one key of a value that is a JSON object.
//!
//! The engine signs in as the deployment's service account: from the
//! metadata server on GKE (workload identity) and Compute Engine, or from the
//! key file `GOOGLE_APPLICATION_CREDENTIALS` names, by signing the assertion
//! Google's OAuth endpoint exchanges for a token. Those are what Google's own
//! libraries read. `DONAT_GCP_METADATA_ENDPOINT` and
//! `DONAT_GCP_SECRETS_ENDPOINT` replace the metadata server and
//! `https://secretmanager.googleapis.com` (a stand).
//!
//! No secret value, private key or token reaches a log or an error.

use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value as Json, json};

use super::Environment;

pub const GCP_SCHEME: &str = "gcpsm://";

const KEY_FILE: &str = "GOOGLE_APPLICATION_CREDENTIALS";
const METADATA_ENDPOINT: &str = "DONAT_GCP_METADATA_ENDPOINT";
const SECRETS_ENDPOINT: &str = "DONAT_GCP_SECRETS_ENDPOINT";
const DEFAULT_METADATA: &str = "http://metadata.google.internal";
const DEFAULT_SECRETS: &str = "https://secretmanager.googleapis.com";
const SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
const TIMEOUT: Duration = Duration::from_secs(10);

/// A parsed `gcpsm://` reference: the resource name of the version to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcpReference {
    /// `projects/<p>/secrets/<s>/versions/<v>`.
    pub version: String,
    pub key: Option<String>,
}

fn segment_ok(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 255
        && segment
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
        && segment != "."
        && segment != ".."
}

pub fn parse_gcp(reference: &str) -> Result<GcpReference, String> {
    let rest = reference
        .strip_prefix(GCP_SCHEME)
        .ok_or_else(|| format!("not a {GCP_SCHEME} reference"))?;
    let (path, key) = match rest.split_once('#') {
        Some((_, "")) => return Err("the key after '#' is empty".to_string()),
        Some((path, key)) => (path, Some(key.to_string())),
        None => (rest, None),
    };
    let parts: Vec<&str> = path.split('/').collect();
    let version = match parts.as_slice() {
        ["projects", project, "secrets", secret] if segment_ok(project) && segment_ok(secret) => {
            format!("projects/{project}/secrets/{secret}/versions/latest")
        }
        ["projects", project, "secrets", secret, "versions", version]
            if segment_ok(project) && segment_ok(secret) && segment_ok(version) =>
        {
            format!("projects/{project}/secrets/{secret}/versions/{version}")
        }
        _ => {
            return Err(
                "a reference is gcpsm://projects/<project>/secrets/<secret>[/versions/<version>]"
                    .to_string(),
            );
        }
    };
    Ok(GcpReference { version, key })
}

/// A Secret Manager client signed in for the life of one resolution.
pub(super) struct SecretManager {
    http: reqwest::Client,
    token: String,
    endpoint: String,
}

impl SecretManager {
    pub(super) async fn sign_in(env: &dyn Environment) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .map_err(|error| format!("the Google client could not be built: {error}"))?;
        let token = match env.get(KEY_FILE) {
            Some(path) => {
                let key = env.file(&path).ok_or_else(|| {
                    format!("a gcpsm:// reference could not read the key file {KEY_FILE} names")
                })?;
                token_from_key_file(&http, &key).await?
            }
            None => {
                let base = env
                    .get(METADATA_ENDPOINT)
                    .unwrap_or_else(|| DEFAULT_METADATA.to_string());
                token_from_metadata(&http, &base).await?
            }
        };
        Ok(Self {
            http,
            token,
            endpoint: env
                .get(SECRETS_ENDPOINT)
                .unwrap_or_else(|| DEFAULT_SECRETS.to_string()),
        })
    }

    pub(super) async fn read(&self, reference: &GcpReference) -> Result<String, String> {
        let url = format!(
            "{}/v1/{}:access",
            self.endpoint.trim_end_matches('/'),
            reference.version
        );
        let response = self
            .http
            .get(url)
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|error| {
                format!(
                    "Google Secret Manager could not be reached: {}",
                    error.without_url()
                )
            })?;
        let status = response.status();
        let answer: Json = response.json().await.unwrap_or(Json::Null);
        if !status.is_success() {
            let code = answer
                .pointer("/error/status")
                .and_then(Json::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
            return Err(format!("Google Secret Manager refused: {code}"));
        }
        let data = answer
            .pointer("/payload/data")
            .and_then(Json::as_str)
            .ok_or("the secret version has no payload")?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|_| "the secret's payload is not base64".to_string())?;
        let value = String::from_utf8(bytes).map_err(|_| "the secret is not text".to_string())?;
        super::key_of(&value, reference.key.as_deref())
    }
}

/// The service account's token from the metadata server.
async fn token_from_metadata(http: &reqwest::Client, base: &str) -> Result<String, String> {
    let url = format!(
        "{}/computeMetadata/v1/instance/service-accounts/default/token",
        base.trim_end_matches('/')
    );
    let response = http
        .get(url)
        .header("Metadata-Flavor", "Google")
        .send()
        .await
        .map_err(|_| {
            format!(
                "a gcpsm:// reference needs the metadata server (GKE, Compute Engine) or {KEY_FILE}"
            )
        })?;
    if !response.status().is_success() {
        return Err(format!(
            "the metadata server answered {} for the service account's token",
            response.status().as_u16()
        ));
    }
    let answer: Json = response.json().await.unwrap_or(Json::Null);
    answer
        .get("access_token")
        .and_then(Json::as_str)
        .map(str::to_string)
        .ok_or_else(|| "the metadata server answered without a token".to_string())
}

/// A token for the service account a key file holds: an RS256 assertion,
/// exchanged at the key's token URI.
async fn token_from_key_file(http: &reqwest::Client, key: &str) -> Result<String, String> {
    let key: Json =
        serde_json::from_str(key).map_err(|_| format!("the file {KEY_FILE} names is not JSON"))?;
    let field = |name: &str| {
        key.get(name)
            .and_then(Json::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("the key file has no `{name}`"))
    };
    // Only a service account's key: an external account (workload identity
    // federation) or a person's credentials are other files.
    match key.get("type").and_then(Json::as_str) {
        Some("service_account") => {}
        other => {
            return Err(format!(
                "the key file is `{}`, and only a service account's key (`service_account`) is read",
                other.unwrap_or("of no type")
            ));
        }
    }
    let email = field("client_email")?;
    let private_key = field("private_key")?;
    let token_uri = key
        .get("token_uri")
        .and_then(Json::as_str)
        .unwrap_or("https://oauth2.googleapis.com/token")
        .to_string();
    super::azure::secure_url("the key file's token_uri", &token_uri)?;
    let now = chrono::Utc::now().timestamp();
    let claims = json!({
        "iss": email, "scope": SCOPE, "aud": token_uri, "iat": now, "exp": now + 3600
    });
    let signing_key = jsonwebtoken::EncodingKey::from_rsa_pem(private_key.as_bytes())
        .map_err(|_| "the key file's private key is not an RSA key".to_string())?;
    let assertion = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
        &claims,
        &signing_key,
    )
    .map_err(|_| "the assertion could not be signed".to_string())?;
    let response = http
        .post(&token_uri)
        .form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
            ("assertion", assertion.as_str()),
        ])
        .send()
        .await
        .map_err(|error| {
            format!(
                "Google's token endpoint could not be reached: {}",
                error.without_url()
            )
        })?;
    let status = response.status();
    let answer: Json = response.json().await.unwrap_or(Json::Null);
    if !status.is_success() {
        let code = answer
            .get("error")
            .and_then(Json::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return Err(format!(
            "Google refused the service account's sign-in: {code}"
        ));
    }
    answer
        .get("access_token")
        .and_then(Json::as_str)
        .map(str::to_string)
        .ok_or_else(|| "Google answered without a token".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_names_a_project_a_secret_and_maybe_a_version_and_key() {
        assert_eq!(
            parse_gcp("gcpsm://projects/acme/secrets/db").unwrap(),
            GcpReference {
                version: "projects/acme/secrets/db/versions/latest".into(),
                key: None
            }
        );
        assert_eq!(
            parse_gcp("gcpsm://projects/acme/secrets/db/versions/3#url").unwrap(),
            GcpReference {
                version: "projects/acme/secrets/db/versions/3".into(),
                key: Some("url".into())
            }
        );
        assert!(parse_gcp("gcpsm://acme/db").is_err());
        assert!(parse_gcp("gcpsm://projects/../secrets/db").is_err());
        assert!(parse_gcp("gcpsm://projects/a/secrets/b/versions/1/extra").is_err());
        assert!(parse_gcp("gcpsm://projects/a/secrets/b#").is_err());
    }
}
