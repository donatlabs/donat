//! `awssm://` references: a secret of AWS Secrets Manager (ADR
//! operations/012, extended).
//!
//! A reference is `awssm://<secret-id>` for the whole secret string, or
//! `awssm://<secret-id>#<key>` for one key of a secret that holds a JSON
//! object. The secret id is the secret's name or its ARN. The region is the
//! ARN's, else `AWS_REGION`, else `AWS_DEFAULT_REGION`.
//!
//! The engine signs its requests itself (Signature Version 4), with the
//! credentials the AWS environment provides: `AWS_ACCESS_KEY_ID`,
//! `AWS_SECRET_ACCESS_KEY` and, for temporary credentials,
//! `AWS_SESSION_TOKEN`; or, on EKS with IAM roles for service accounts,
//! `AWS_ROLE_ARN` and `AWS_WEB_IDENTITY_TOKEN_FILE`, exchanged once with STS
//! for temporary credentials. `DONAT_AWS_SECRETS_ENDPOINT` and
//! `DONAT_AWS_STS_ENDPOINT` replace the public endpoints (a VPC endpoint, a
//! test stand).
//!
//! No secret value, credential or signature is ever logged or put in an
//! error: a refusal names the variable, the reference and AWS's error type.

use std::time::Duration;

use hmac::{Hmac, Mac};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

use super::Environment;

pub const AWS_SCHEME: &str = "awssm://";

const ACCESS_KEY_ID: &str = "AWS_ACCESS_KEY_ID";
const SECRET_ACCESS_KEY: &str = "AWS_SECRET_ACCESS_KEY";
const SESSION_TOKEN: &str = "AWS_SESSION_TOKEN";
const REGION: &str = "AWS_REGION";
const DEFAULT_REGION: &str = "AWS_DEFAULT_REGION";
const ROLE_ARN: &str = "AWS_ROLE_ARN";
const WEB_IDENTITY_TOKEN_FILE: &str = "AWS_WEB_IDENTITY_TOKEN_FILE";
const SECRETS_ENDPOINT: &str = "DONAT_AWS_SECRETS_ENDPOINT";
const CONTAINER_FULL_URI: &str = "AWS_CONTAINER_CREDENTIALS_FULL_URI";
const CONTAINER_RELATIVE_URI: &str = "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI";
const CONTAINER_AUTH_TOKEN_FILE: &str = "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE";
const CONTAINER_AUTH_TOKEN: &str = "AWS_CONTAINER_AUTHORIZATION_TOKEN";
const STS_ENDPOINT: &str = "DONAT_AWS_STS_ENDPOINT";
const SERVICE: &str = "secretsmanager";

/// The variables a sign-in to AWS reads: never references themselves.
pub(super) const SIGN_IN_VARIABLES: [&str; 5] = [
    ACCESS_KEY_ID,
    SECRET_ACCESS_KEY,
    SESSION_TOKEN,
    ROLE_ARN,
    CONTAINER_AUTH_TOKEN,
];
const TIMEOUT: Duration = Duration::from_secs(10);

/// A parsed `awssm://` reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwsReference {
    pub secret_id: String,
    pub key: Option<String>,
    /// The region an ARN names.
    pub region: Option<String>,
}

pub fn parse_aws(reference: &str) -> Result<AwsReference, String> {
    let rest = reference
        .strip_prefix(AWS_SCHEME)
        .ok_or_else(|| format!("not an {AWS_SCHEME} reference"))?;
    let (secret_id, key) = match rest.rsplit_once('#') {
        Some((id, "")) => {
            return Err(format!("the key after '#' is empty in `{id}#`"));
        }
        Some((id, key)) => (id, Some(key.to_string())),
        None => (rest, None),
    };
    if secret_id.is_empty() {
        return Err("a secret name or ARN is needed after awssm://".to_string());
    }
    if secret_id
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err("a secret id has no spaces".to_string());
    }
    // arn:aws:secretsmanager:<region>:<account>:secret:<name>
    let region = secret_id.strip_prefix("arn:").and_then(|arn| {
        let parts: Vec<&str> = arn.splitn(5, ':').collect();
        (parts.len() == 5
            && parts[0].starts_with("aws")
            && parts[1] == SERVICE
            && !parts[2].is_empty())
        .then(|| parts[2].to_string())
    });
    if secret_id.starts_with("arn:") && region.is_none() {
        return Err("an ARN must be a Secrets Manager ARN with a region".to_string());
    }
    Ok(AwsReference {
        secret_id: secret_id.to_string(),
        key,
        region,
    })
}

/// A region code as AWS spells one; anything else would be put into a
/// host name.
fn valid_region(region: &str) -> Result<&str, String> {
    if !region.is_empty()
        && region.len() <= 32
        && region
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        Ok(region)
    } else {
        Err(format!("`{region}` is not an AWS region code"))
    }
}

/// The domain of a region's public endpoints: China, the isolated regions and
/// the European Sovereign Cloud are not under amazonaws.com.
fn domain(region: &str) -> &'static str {
    if region.starts_with("cn-") {
        "amazonaws.com.cn"
    } else if region.starts_with("us-isob-") {
        "sc2s.sgov.gov"
    } else if region.starts_with("us-iso-") {
        "c2s.ic.gov"
    } else if region.starts_with("eusc-") {
        "amazonaws.eu"
    } else {
        "amazonaws.com"
    }
}

/// An endpoint override: a scheme, a host and a port, and nothing the
/// signature would have to cover besides.
fn endpoint_url(variable: &str, endpoint: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(endpoint).map_err(|_| format!("{variable} is not a URL"))?;
    if url.host_str().is_none() || !matches!(url.path(), "" | "/") || url.query().is_some() {
        return Err(format!(
            "{variable} must be a scheme, a host and a port, with no path"
        ));
    }
    Ok(url)
}

/// Credentials a request is signed with.
#[derive(Clone)]
struct Credentials {
    access_key_id: String,
    secret_access_key: String,
    session_token: Option<String>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// The SigV4 signing key for one day, region and service.
fn signing_key(secret: &str, date: &str, region: &str, service: &str) -> Vec<u8> {
    let day = hmac(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let region = hmac(&day, region.as_bytes());
    let service = hmac(&region, service.as_bytes());
    hmac(&service, b"aws4_request")
}

/// One request to sign: what SigV4 reads of it.
struct Signable<'a> {
    method: &'a str,
    path: &'a str,
    /// Already in canonical form: names and values encoded, sorted.
    query: &'a str,
    /// Lower-cased names, with their values; `host` and `x-amz-date` among them.
    headers: Vec<(String, String)>,
    payload: &'a [u8],
}

/// The `Authorization` header SigV4 gives `request`, and the canonical
/// request's hash (for tests).
fn authorization(
    request: &Signable<'_>,
    access_key_id: &str,
    secret: &str,
    region: &str,
    service: &str,
    amz_date: &str,
) -> (String, String) {
    let mut headers = request.headers.clone();
    headers.sort_by(|a, b| a.0.cmp(&b.0));
    let canonical_headers: String = headers
        .iter()
        .map(|(name, value)| {
            // Trimmed, and runs of spaces inside made one, as AWS's
            // canonical form has it.
            let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{name}:{value}\n")
        })
        .collect();
    let signed_headers = headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let canonical_request = format!(
        "{}\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{}",
        request.method,
        request.path,
        request.query,
        sha256_hex(request.payload)
    );
    let request_hash = sha256_hex(canonical_request.as_bytes());
    let date = &amz_date[..8];
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{request_hash}");
    let signature = hex(&hmac(
        &signing_key(secret, date, region, service),
        string_to_sign.as_bytes(),
    ));
    (
        format!(
            "AWS4-HMAC-SHA256 Credential={access_key_id}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
        ),
        request_hash,
    )
}

/// A Secrets Manager client for the life of one resolution.
pub(super) struct SecretsManager {
    http: reqwest::Client,
    credentials: Credentials,
    default_region: Option<String>,
    endpoint: Option<String>,
}

impl SecretsManager {
    pub(super) async fn sign_in(env: &dyn Environment) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .map_err(|error| format!("the AWS client could not be built: {error}"))?;
        let default_region = env.get(REGION).or_else(|| env.get(DEFAULT_REGION));
        let credentials = match (env.get(ACCESS_KEY_ID), env.get(SECRET_ACCESS_KEY)) {
            (Some(access_key_id), Some(secret_access_key)) => Credentials {
                access_key_id,
                secret_access_key,
                session_token: env.get(SESSION_TOKEN),
            },
            _ => match (env.get(ROLE_ARN), env.get(WEB_IDENTITY_TOKEN_FILE)) {
                (Some(role), Some(file)) => {
                    let token = env.file(&file).map(|token| token.trim().to_string()).ok_or_else(|| {
                        format!("an awssm:// reference could not read the web identity token at {WEB_IDENTITY_TOKEN_FILE}")
                    })?;
                    let endpoint = env
                        .get(STS_ENDPOINT)
                        .map(|endpoint| {
                            endpoint_url(STS_ENDPOINT, &endpoint).map(|url| url.to_string())
                        })
                        .unwrap_or_else(|| match &default_region {
                            Some(region) => valid_region(region)
                                .map(|region| format!("https://sts.{region}.{}", domain(region))),
                            None => Ok("https://sts.amazonaws.com".to_string()),
                        })?;
                    assume_role_with_web_identity(&http, &endpoint, &role, &token).await?
                }
                _ => match container_endpoint(env)? {
                    Some((uri, authorization)) => {
                        container_credentials(&http, &uri, authorization.as_deref()).await?
                    }
                    None => {
                        return Err(format!(
                            "an awssm:// reference needs AWS credentials: {ACCESS_KEY_ID} and {SECRET_ACCESS_KEY}, {ROLE_ARN} and {WEB_IDENTITY_TOKEN_FILE}, or the container credentials EKS Pod Identity and ECS provide ({CONTAINER_FULL_URI}, {CONTAINER_RELATIVE_URI})"
                        ));
                    }
                },
            },
        };
        Ok(Self {
            http,
            credentials,
            default_region,
            endpoint: env.get(SECRETS_ENDPOINT),
        })
    }

    pub(super) async fn read(&self, reference: &AwsReference) -> Result<String, String> {
        let region = reference
            .region
            .clone()
            .or_else(|| self.default_region.clone())
            .ok_or_else(|| {
                format!(
                    "the secret's region is unknown: set {REGION}, or name the secret by its ARN"
                )
            })?;
        let region = valid_region(&region)?.to_string();
        let url = match &self.endpoint {
            Some(endpoint) => endpoint_url(SECRETS_ENDPOINT, endpoint)?,
            None => reqwest::Url::parse(&format!("https://{SERVICE}.{region}.{}", domain(&region)))
                .map_err(|_| format!("`{region}` makes no endpoint"))?,
        };
        let host = match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_string(),
            _ => return Err(format!("{SECRETS_ENDPOINT} names no host")),
        };
        let body = serde_json::json!({ "SecretId": reference.secret_id }).to_string();
        let amz_date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let mut headers = vec![
            (
                "content-type".to_string(),
                "application/x-amz-json-1.1".to_string(),
            ),
            ("host".to_string(), host),
            ("x-amz-date".to_string(), amz_date.clone()),
            (
                "x-amz-target".to_string(),
                "secretsmanager.GetSecretValue".to_string(),
            ),
        ];
        if let Some(token) = &self.credentials.session_token {
            headers.push(("x-amz-security-token".to_string(), token.clone()));
        }
        let (authorization, _) = authorization(
            &Signable {
                method: "POST",
                path: "/",
                query: "",
                headers: headers.clone(),
                payload: body.as_bytes(),
            },
            &self.credentials.access_key_id,
            &self.credentials.secret_access_key,
            &region,
            SERVICE,
            &amz_date,
        );
        let mut request = self
            .http
            .post(url)
            .body(body)
            .header("authorization", authorization);
        for (name, value) in headers.iter().filter(|(name, _)| name != "host") {
            request = request.header(name.as_str(), value.as_str());
        }
        let response = request.send().await.map_err(|error| {
            format!(
                "AWS Secrets Manager could not be reached: {}",
                error.without_url()
            )
        })?;
        let status = response.status();
        let answer: Json = response.json().await.unwrap_or(Json::Null);
        if !status.is_success() {
            // AWS names the kind of failure in `__type`; its message may
            // quote the request, so only the kind is said.
            let kind = answer
                .get("__type")
                .and_then(Json::as_str)
                .map(|kind| kind.rsplit('#').next().unwrap_or(kind).to_string())
                .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
            return Err(format!("AWS Secrets Manager refused: {kind}"));
        }
        let Some(secret) = answer.get("SecretString").and_then(Json::as_str) else {
            return Err("the secret holds no string (a binary secret is not read)".to_string());
        };
        match &reference.key {
            None => Ok(secret.to_string()),
            Some(key) => {
                let object: Json = serde_json::from_str(secret).map_err(|_| {
                    format!("the secret is not a JSON object, so it has no key `{key}`")
                })?;
                match object.get(key) {
                    Some(Json::String(value)) => Ok(value.clone()),
                    Some(Json::Number(number)) => Ok(number.to_string()),
                    Some(Json::Bool(flag)) => Ok(flag.to_string()),
                    Some(_) => Err(format!("the key `{key}` is not a string")),
                    None => Err(format!("the secret has no key `{key}`")),
                }
            }
        }
    }
}

/// Where a container's credentials are served, and the authorization to
/// send: EKS Pod Identity gives a full URI and a token file, ECS a path on
/// its link-local agent.
fn container_endpoint(env: &dyn Environment) -> Result<Option<(String, Option<String>)>, String> {
    let authorization = match (
        env.get(CONTAINER_AUTH_TOKEN_FILE),
        env.get(CONTAINER_AUTH_TOKEN),
    ) {
        (Some(file), _) => Some(
            env.file(&file)
                .map(|token| token.trim().to_string())
                .ok_or_else(|| {
                    format!("an awssm:// reference could not read {CONTAINER_AUTH_TOKEN_FILE}")
                })?,
        ),
        (None, token) => token,
    };
    // As the SDKs read them: the ECS path first, then a full URI, which must
    // be https or one of the agents' own addresses.
    if let Some(path) = env.get(CONTAINER_RELATIVE_URI) {
        return Ok(Some((format!("http://169.254.170.2{path}"), authorization)));
    }
    let Some(uri) = env.get(CONTAINER_FULL_URI) else {
        return Ok(None);
    };
    let url =
        reqwest::Url::parse(&uri).map_err(|_| format!("{CONTAINER_FULL_URI} is not a URL"))?;
    let agent = matches!(
        url.host_str(),
        Some(
            "127.0.0.1"
                | "localhost"
                | "[::1]"
                | "169.254.170.2"
                | "169.254.170.23"
                | "[fd00:ec2::23]"
        )
    );
    if url.scheme() == "https" || (url.scheme() == "http" && agent) {
        Ok(Some((uri, authorization)))
    } else {
        Err(format!(
            "{CONTAINER_FULL_URI} must be https, or http to the container credential agent"
        ))
    }
}

/// Temporary credentials from the container's credential endpoint.
async fn container_credentials(
    http: &reqwest::Client,
    uri: &str,
    authorization: Option<&str>,
) -> Result<Credentials, String> {
    let mut request = http.get(uri);
    if let Some(authorization) = authorization {
        request = request.header("authorization", authorization);
    }
    let response = request.send().await.map_err(|error| {
        format!(
            "the container credential endpoint could not be reached: {}",
            error.without_url()
        )
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "the container credential endpoint answered {}",
            status.as_u16()
        ));
    }
    let answer: Json = response
        .json()
        .await
        .map_err(|_| "the container credential endpoint answered no JSON".to_string())?;
    let field = |name: &str| answer.get(name).and_then(Json::as_str).map(str::to_string);
    match (field("AccessKeyId"), field("SecretAccessKey")) {
        (Some(access_key_id), Some(secret_access_key)) => Ok(Credentials {
            access_key_id,
            secret_access_key,
            session_token: field("Token"),
        }),
        _ => Err("the container credential endpoint answered without credentials".to_string()),
    }
}

/// Temporary credentials for `role`, given the service account's token: STS
/// `AssumeRoleWithWebIdentity`, which takes no signature.
async fn assume_role_with_web_identity(
    http: &reqwest::Client,
    endpoint: &str,
    role: &str,
    token: &str,
) -> Result<Credentials, String> {
    let response = http
        .post(endpoint)
        .form(&[
            ("Action", "AssumeRoleWithWebIdentity"),
            ("Version", "2011-06-15"),
            ("RoleArn", role),
            ("RoleSessionName", "donat"),
            ("WebIdentityToken", token),
        ])
        .send()
        .await
        .map_err(|error| format!("AWS STS could not be reached: {}", error.without_url()))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        let code = element(&text, "Code").unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return Err(format!("AWS STS refused the web identity: {code}"));
    }
    match (
        element(&text, "AccessKeyId"),
        element(&text, "SecretAccessKey"),
        element(&text, "SessionToken"),
    ) {
        (Some(access_key_id), Some(secret_access_key), Some(session_token)) => Ok(Credentials {
            access_key_id,
            secret_access_key,
            session_token: Some(session_token),
        }),
        _ => Err("AWS STS answered without credentials".to_string()),
    }
}

/// The text of the first `<name>` element of an XML answer.
fn element(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&format!("</{name}>"))? + start;
    Some(xml[start..end].trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_names_a_secret_and_maybe_a_key() {
        assert_eq!(
            parse_aws("awssm://prod/donat#database_url").unwrap(),
            AwsReference {
                secret_id: "prod/donat".into(),
                key: Some("database_url".into()),
                region: None
            }
        );
        assert_eq!(parse_aws("awssm://prod/token").unwrap().key, None);
        let arn = parse_aws(
            "awssm://arn:aws:secretsmanager:eu-west-1:123456789012:secret:prod/donat-AbCdEf#url",
        )
        .unwrap();
        assert_eq!(arn.region.as_deref(), Some("eu-west-1"));
        assert_eq!(
            arn.secret_id,
            "arn:aws:secretsmanager:eu-west-1:123456789012:secret:prod/donat-AbCdEf"
        );
        assert!(parse_aws("awssm://").is_err());
        assert!(parse_aws("awssm://x#").is_err());
        assert!(parse_aws("awssm://a b").is_err());
        assert!(parse_aws("awssm://arn:aws:s3:::bucket").is_err());
    }

    /// AWS's published example of deriving a signing key (General Reference,
    /// "Signature Version 4 signing process").
    #[test]
    fn the_signing_key_is_derived_as_aws_documents() {
        assert_eq!(
            hex(&signing_key(
                "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
                "20150830",
                "us-east-1",
                "iam"
            )),
            "c4afb1cc5771d871763a393e44b703571b55cc28424d1a5e86da6ed3c154a4b9"
        );
    }

    /// AWS's published example request (IAM ListUsers), signed end to end.
    #[test]
    fn a_request_is_signed_as_aws_documents() {
        let (header, request_hash) = authorization(
            &Signable {
                method: "GET",
                path: "/",
                query: "Action=ListUsers&Version=2010-05-08",
                headers: vec![
                    (
                        "content-type".into(),
                        "application/x-www-form-urlencoded; charset=utf-8".into(),
                    ),
                    ("host".into(), "iam.amazonaws.com".into()),
                    ("x-amz-date".into(), "20150830T123600Z".into()),
                ],
                payload: b"",
            },
            "AKIDEXAMPLE",
            "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            "iam",
            "20150830T123600Z",
        );
        assert_eq!(
            request_hash,
            "f536975d06c0309214f805bb90ccff089219ecd68b2577efef23edd43b7e1a59"
        );
        assert_eq!(
            header,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/iam/aws4_request, SignedHeaders=content-type;host;x-amz-date, Signature=5d672d79c15b13162d9279b0855cfba6789a8edb4c82c400e06b5924a6f2b5d7"
        );
    }

    /// The request the engine sends — a JSON POST with a session token —
    /// signed as an independent SigV4 implementation signs it.
    #[test]
    fn a_get_secret_value_request_is_signed_with_its_session_token() {
        let (header, _) = authorization(
            &Signable {
                method: "POST",
                path: "/",
                query: "",
                headers: vec![
                    ("content-type".into(), "application/x-amz-json-1.1".into()),
                    (
                        "host".into(),
                        "secretsmanager.eu-west-1.amazonaws.com".into(),
                    ),
                    ("x-amz-date".into(), "20261130T010203Z".into()),
                    (
                        "x-amz-security-token".into(),
                        "FQoGZXIvYXdzEJr//////////wEaDGFQ+KMtoken=".into(),
                    ),
                    (
                        "x-amz-target".into(),
                        "secretsmanager.GetSecretValue".into(),
                    ),
                ],
                payload: br#"{"SecretId":"prod/donat"}"#,
            },
            "AKIDEXAMPLE",
            "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
            "eu-west-1",
            "secretsmanager",
            "20261130T010203Z",
        );
        assert_eq!(
            header,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261130/eu-west-1/secretsmanager/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-security-token;x-amz-target, Signature=d8263af3992e0767f98f9a65dd9972164f0c55d93089d38d016ba6c360cf5ebf"
        );
    }

    #[test]
    fn a_region_is_a_code_and_its_partition_names_the_domain() {
        assert!(valid_region("eu-west-1").is_ok());
        assert!(valid_region("evil.example?").is_err());
        assert!(valid_region("").is_err());
        assert_eq!(domain("cn-north-1"), "amazonaws.com.cn");
        assert_eq!(domain("us-iso-east-1"), "c2s.ic.gov");
        assert_eq!(domain("us-isob-east-1"), "sc2s.sgov.gov");
        assert_eq!(domain("us-gov-west-1"), "amazonaws.com");
        assert!(
            endpoint_url(
                "E",
                "https://vpce-1.secretsmanager.eu-west-1.vpce.amazonaws.com"
            )
            .is_ok()
        );
        assert!(endpoint_url("E", "http://127.0.0.1:4566/").is_ok());
        assert!(endpoint_url("E", "https://gateway.example/prefix").is_err());
        assert!(endpoint_url("E", "https://gateway.example/?x=1").is_err());
        assert_eq!(
            parse_aws("awssm://arn:aws-cn:secretsmanager:cn-north-1:1:secret:x")
                .unwrap()
                .region
                .as_deref(),
            Some("cn-north-1")
        );
    }

    #[test]
    fn an_sts_answer_is_read_for_its_credentials() {
        let xml = "<AssumeRoleWithWebIdentityResponse><AssumeRoleWithWebIdentityResult><Credentials>\
                   <AccessKeyId>ASIA1</AccessKeyId><SecretAccessKey>s3cr3t</SecretAccessKey>\
                   <SessionToken>tok</SessionToken></Credentials></AssumeRoleWithWebIdentityResult>\
                   </AssumeRoleWithWebIdentityResponse>";
        assert_eq!(element(xml, "AccessKeyId").as_deref(), Some("ASIA1"));
        assert_eq!(element(xml, "SessionToken").as_deref(), Some("tok"));
        assert_eq!(element(xml, "Missing"), None);
    }
}
