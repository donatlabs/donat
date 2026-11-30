//! Credentials read from a secret store at start-up (ADR operations/012): an
//! environment variable whose value is a `vault://` reference is replaced by
//! the secret before anything reads it, and a reference that cannot be read
//! stops the command, naming the variable and never a value.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;

use donat_conformance::{VALIDATE_SESSION_ENV, engine_binary, pg_admin_url};

/// A Vault that signs an AppRole in as `t-1` and serves one KV v2 secret,
/// `secret/donat`, to that token. It answers `answers` requests and stops.
fn stub_vault(database_url: String, answers: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the stub Vault");
    let addr = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().take(answers) {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut token = None;
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("x-vault-token:") {
                    token = Some(value.trim().to_string());
                }
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let body = String::from_utf8_lossy(&body);
            let (status, answer) = if request_line.starts_with("POST /v1/auth/approle/login")
                && body.contains("\"role_id\":\"role-1\"")
                && body.contains("\"secret_id\":\"secret-1\"")
            {
                ("200 OK", r#"{"auth":{"client_token":"t-1"}}"#.to_string())
            } else if request_line.starts_with("GET /v1/secret/data/donat ")
                && token.as_deref() == Some("t-1")
            {
                (
                    "200 OK",
                    serde_json::json!({ "data": { "data": { "database_url": database_url } } })
                        .to_string(),
                )
            } else {
                (
                    "403 Forbidden",
                    r#"{"errors":["permission denied"]}"#.to_string(),
                )
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    addr
}

fn metadata_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("dist_secret_store_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("databases")).unwrap();
    std::fs::write(dir.join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(
        dir.join("databases/databases.yaml"),
        "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables: []\n",
    )
    .unwrap();
    dir
}

fn validate(dir: &std::path::Path, vault: &str, reference: &str, approle: bool) -> (bool, String) {
    let mut command = Command::new(engine_binary());
    command
        .args(["validate", "--metadata-dir"])
        .arg(dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", reference)
        .env("VAULT_ADDR", vault)
        .env_remove("VAULT_TOKEN");
    if approle {
        command
            .env("DONAT_VAULT_APPROLE_ROLE_ID", "role-1")
            .env("DONAT_VAULT_APPROLE_SECRET_ID", "secret-1");
    }
    let output = command.output().expect("run donat validate");
    let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
    said.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), said)
}

#[test]
fn a_credential_is_read_from_vault_before_anything_reads_it() {
    let database_url = pg_admin_url();
    let dir = metadata_dir("read");
    let vault = stub_vault(database_url.clone(), 2);
    let (ok, said) = validate(&dir, &vault, "vault://secret/donat#database_url", true);
    assert!(ok, "{said}");
    assert!(
        !said.contains(&database_url),
        "a secret was printed:\n{said}"
    );
}

#[test]
fn a_reference_that_cannot_be_read_stops_the_command_naming_the_variable() {
    let database_url = pg_admin_url();
    let dir = metadata_dir("refused");
    // A key the secret does not have.
    let vault = stub_vault(database_url.clone(), 2);
    let (ok, said) = validate(&dir, &vault, "vault://secret/donat#no_such_key", true);
    assert!(!ok, "{said}");
    assert!(
        said.contains("DONAT_DATABASE_URL (vault://secret/donat#no_such_key): the secret has no key `no_such_key`"),
        "{said}"
    );
    assert!(
        !said.contains(&database_url),
        "a secret was printed:\n{said}"
    );

    // A path the token may not read.
    let vault = stub_vault(database_url.clone(), 2);
    let (ok, said) = validate(&dir, &vault, "vault://secret/other#database_url", true);
    assert!(!ok);
    assert!(
        said.contains("DONAT_DATABASE_URL (vault://secret/other#database_url): Vault answered 403"),
        "{said}"
    );

    // No way to sign in.
    let vault = stub_vault(database_url, 0);
    let (ok, said) = validate(&dir, &vault, "vault://secret/donat#database_url", false);
    assert!(!ok);
    assert!(
        said.contains("a vault:// reference needs a way to sign in to Vault"),
        "{said}"
    );
}

// ------------------------------------------------ AWS Secrets Manager

/// AWS Secrets Manager and STS on one port. `GetSecretValue` of `prod/donat`
/// answers `{"database_url": …}` to a request signed for eu-west-1 with
/// `AKIDTEST`, or with `ASIATEST` and the session token `tok-9` that
/// `AssumeRoleWithWebIdentity` hands out for the token `jwt-1`. Anything else
/// is refused the way AWS refuses it.
fn stub_aws(database_url: String, answers: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind the stub AWS");
    let addr = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().take(answers) {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut headers = std::collections::HashMap::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    let name = name.trim().to_ascii_lowercase();
                    if name == "content-length" {
                        length = value.trim().parse().unwrap_or(0);
                    }
                    headers.insert(name, value.trim().to_string());
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let body = String::from_utf8_lossy(&body).into_owned();
            let header = |name: &str| headers.get(name).cloned().unwrap_or_default();
            let signed_by = |key: &str| {
                let authorization = header("authorization");
                authorization.starts_with(&format!("AWS4-HMAC-SHA256 Credential={key}/"))
                    && authorization.contains("/eu-west-1/secretsmanager/aws4_request")
                    && authorization.contains("SignedHeaders=content-type;host;x-amz-date;")
                    && authorization.contains("x-amz-target")
                    && authorization.contains(", Signature=")
            };
            let (status, content_type, answer) = if body
                .contains("Action=AssumeRoleWithWebIdentity")
            {
                if body.contains("WebIdentityToken=jwt-1")
                    && body.contains("RoleArn=arn%3Aaws%3Aiam%3A%3A1%3Arole%2Fdonat")
                {
                    ("200 OK", "text/xml", "<AssumeRoleWithWebIdentityResponse><AssumeRoleWithWebIdentityResult><Credentials><AccessKeyId>ASIATEST</AccessKeyId><SecretAccessKey>sts-secret</SecretAccessKey><SessionToken>tok-9</SessionToken></Credentials></AssumeRoleWithWebIdentityResult></AssumeRoleWithWebIdentityResponse>".to_string())
                } else {
                    ("403 Forbidden", "text/xml", "<ErrorResponse><Error><Code>InvalidIdentityToken</Code></Error></ErrorResponse>".to_string())
                }
            } else if header("x-amz-target") == "secretsmanager.GetSecretValue"
                && (signed_by("AKIDTEST")
                    || (signed_by("ASIATEST") && header("x-amz-security-token") == "tok-9"))
            {
                if body.contains("\"SecretId\":\"prod/nul\"") {
                    let secret =
                        serde_json::json!({ "database_url": "pw-NUL-SECRET\u{0}x" }).to_string();
                    (
                        "200 OK",
                        "application/x-amz-json-1.1",
                        serde_json::json!({ "SecretString": secret }).to_string(),
                    )
                } else if body.contains("\"SecretId\":\"prod/donat\"") {
                    let secret = serde_json::json!({ "database_url": database_url }).to_string();
                    (
                        "200 OK",
                        "application/x-amz-json-1.1",
                        serde_json::json!({ "Name": "prod/donat", "SecretString": secret })
                            .to_string(),
                    )
                } else {
                    ("400 Bad Request", "application/x-amz-json-1.1", r#"{"__type":"com.amazonaws.secretsmanager#ResourceNotFoundException","message":"Secrets Manager can't find the specified secret."}"#.to_string())
                }
            } else {
                (
                    "400 Bad Request",
                    "application/x-amz-json-1.1",
                    r#"{"__type":"InvalidSignatureException"}"#.to_string(),
                )
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    addr
}

/// `donat validate` with `reference` as the database URL, against the stub at
/// `aws`, with static credentials or the service account's web identity.
fn validate_aws(
    dir: &std::path::Path,
    aws: &str,
    reference: &str,
    credentials: &str,
) -> (bool, String) {
    let mut command = Command::new(engine_binary());
    command
        .args(["validate", "--metadata-dir"])
        .arg(dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", reference)
        .env("DONAT_AWS_SECRETS_ENDPOINT", aws)
        .env("DONAT_AWS_STS_ENDPOINT", aws)
        .env("AWS_REGION", "eu-west-1")
        .env_remove("AWS_ACCESS_KEY_ID")
        .env_remove("AWS_SECRET_ACCESS_KEY")
        .env_remove("AWS_SESSION_TOKEN")
        .env_remove("AWS_ROLE_ARN")
        .env_remove("AWS_WEB_IDENTITY_TOKEN_FILE");
    match credentials {
        "static" => {
            command
                .env("AWS_ACCESS_KEY_ID", "AKIDTEST")
                .env("AWS_SECRET_ACCESS_KEY", "static-secret");
        }
        "web-identity" => {
            let token = dir.join("token");
            std::fs::write(&token, "jwt-1\n").unwrap();
            command
                .env("AWS_ROLE_ARN", "arn:aws:iam::1:role/donat")
                .env("AWS_WEB_IDENTITY_TOKEN_FILE", &token);
        }
        _ => {}
    }
    let output = command.output().expect("run donat validate");
    let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
    said.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), said)
}

#[test]
fn a_credential_is_read_from_aws_secrets_manager_with_either_kind_of_credentials() {
    let database_url = pg_admin_url();
    let dir = metadata_dir("aws_read");
    let aws = stub_aws(database_url.clone(), 1);
    let (ok, said) = validate_aws(&dir, &aws, "awssm://prod/donat#database_url", "static");
    assert!(ok, "{said}");
    assert!(
        !said.contains(&database_url),
        "a secret was printed:\n{said}"
    );

    // On EKS: the service account's token is exchanged for temporary
    // credentials, and the session token signs the request.
    let aws = stub_aws(database_url.clone(), 2);
    let (ok, said) = validate_aws(
        &dir,
        &aws,
        "awssm://prod/donat#database_url",
        "web-identity",
    );
    assert!(ok, "{said}");
    assert!(
        !said.contains(&database_url),
        "a secret was printed:\n{said}"
    );
}

#[test]
fn an_aws_reference_that_cannot_be_read_says_why_and_never_a_value() {
    let database_url = pg_admin_url();
    let dir = metadata_dir("aws_refused");
    let aws = stub_aws(database_url.clone(), 1);
    let (ok, said) = validate_aws(&dir, &aws, "awssm://prod/other#database_url", "static");
    assert!(!ok);
    assert!(
        said.contains("DONAT_DATABASE_URL (awssm://prod/other#database_url): AWS Secrets Manager refused: ResourceNotFoundException"),
        "{said}"
    );

    let aws = stub_aws(database_url.clone(), 1);
    let (ok, said) = validate_aws(&dir, &aws, "awssm://prod/donat#no_such_key", "static");
    assert!(!ok);
    assert!(
        said.contains("the secret has no key `no_such_key`"),
        "{said}"
    );
    assert!(
        !said.contains(&database_url),
        "a secret was printed:\n{said}"
    );

    // A value no environment variable can hold is refused, and not printed.
    let aws = stub_aws(database_url.clone(), 1);
    let (ok, said) = validate_aws(&dir, &aws, "awssm://prod/nul#database_url", "static");
    assert!(!ok);
    assert!(said.contains("the secret holds a NUL character"), "{said}");
    assert!(
        !said.contains("pw-NUL-SECRET"),
        "a secret was printed:\n{said}"
    );

    let aws = stub_aws(database_url, 0);
    let (ok, said) = validate_aws(&dir, &aws, "awssm://prod/donat#database_url", "none");
    assert!(!ok);
    assert!(
        said.contains("an awssm:// reference needs AWS credentials"),
        "{said}"
    );
}
