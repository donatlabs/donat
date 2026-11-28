use std::process::{Command, Output};

fn donat() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_donat"));
    for variable in [
        "DONAT_DATABASE_URL",
        "DONAT_GRAPHQL_DATABASE_URL",
        "DONAT_METADATA_DIR",
    ] {
        command.env_remove(variable);
    }
    command
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn metadata_free_migrate_rejects_source_before_database_resolution() {
    let output = donat()
        .args([
            "migrate",
            "--source",
            "default",
            "--migrations-dir",
            "does-not-matter",
        ])
        .output()
        .expect("donat binary starts");

    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("--source requires --metadata-dir"),
        "unexpected stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn validate_requires_metadata_before_database_resolution() {
    let output = donat()
        .arg("validate")
        .output()
        .expect("donat binary starts");

    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("validate needs --metadata-dir"),
        "unexpected stderr:\n{}",
        stderr(&output)
    );
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn help(args: &[&str]) -> Output {
    let mut command = donat();
    command.arg("help");
    command.args(args);
    command.output().expect("donat binary starts")
}

/// `donat help` answers with no database, no metadata directory and no
/// network, because it reads only what is compiled into the binary.
///
/// This is the property that makes it usable at all: an operator deciding
/// whether this build can talk to a provider has, by definition, not deployed
/// it yet. `donat()` strips the database and metadata variables, so a run that
/// reached for either would fail here rather than in someone's terminal.
#[test]
fn help_describes_the_surface_without_any_deployment() {
    let output = help(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("connectors ("), "{text}");
    assert!(text.contains("capabilities ("), "{text}");
}

/// The index names every compiled module, and a per-deployment module says so
/// rather than reporting zero operations.
///
/// Zero would be a lie of exactly the kind this command exists to avoid: it
/// reads as "this connector does nothing" when the truth is "its declaration
/// needs configuration this command does not have".
#[test]
fn the_connector_index_distinguishes_empty_from_per_deployment() {
    let output = help(&["connectors"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("github"), "{text}");
    let twilio = text
        .lines()
        .find(|line| line.trim_start().starts_with("twilio"))
        .expect("twilio is listed");
    assert!(twilio.contains("per deployment"), "{twilio}");
}

/// One connector prints its operations, and the example it prints names that
/// connector's own credential fields.
#[test]
fn a_connector_page_carries_its_operations_and_a_usable_example() {
    let output = help(&["github"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("https://api.github.com"), "{text}");
    assert!(text.contains("issue.list"), "{text}");
    assert!(text.contains("GET /repos/{owner}/{repo}/issues"), "{text}");
    assert!(text.contains("module: github"), "{text}");
    assert!(text.contains("operation: "), "{text}");
}

/// No help output carries a credential value or the sentinel a test would use
/// for one — a plan is named, never spelled out with its material.
#[test]
fn help_prints_no_credential_material() {
    for topic in [vec![], vec!["connectors"], vec!["github"], vec!["stripe"]] {
        let text = stdout(&help(&topic));
        for forbidden in ["Bearer sk-", "donat-secret-sentinel", "Authorization: "] {
            assert!(
                !text.contains(forbidden),
                "`donat help {}` printed `{forbidden}`",
                topic.join(" ")
            );
        }
    }
}

/// An unknown topic fails, rather than printing nothing and exiting zero.
#[test]
fn an_unknown_help_topic_is_an_error() {
    let output = help(&["not-a-connector"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("no help topic named"),
        "{}",
        stderr(&output)
    );
}

/// The Markdown rendering is Markdown: fenced examples, and operations as
/// headings rather than indented lines that would reflow into a paragraph.
#[test]
fn markdown_help_is_structured_as_markdown() {
    let output = help(&["github", "--format", "markdown"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("# Connector `github`"), "{text}");
    assert!(text.contains("### `issue.list`"), "{text}");
    assert!(text.contains("```yaml"), "{text}");
}

/// A capability page carries the bounds each operation is held to.
///
/// A local operation has no provider to refuse it, so a declared ceiling is
/// the only thing that stops a bad input. An operator sizing a job needs to
/// read those before running it, not after being refused.
#[test]
fn a_capability_page_prints_the_bounds_its_operations_are_held_to() {
    let output = help(&["capabilities", "local.document"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("pdf.render"), "{text}");
    assert!(text.contains("at most"), "{text}");
    assert!(
        text.contains("pages"),
        "the unit is named beside the count: {text}"
    );
}

/// `donat help all` renders every page in one pass, so the whole reference for
/// a build is one command — and, walking the same tables, it cannot describe a
/// connector this binary does not have.
#[test]
fn help_all_renders_every_connector_and_capability() {
    let output = help(&["all", "--format", "markdown"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);

    let index = stdout(&help(&["connectors"]));
    let modules: Vec<&str> = index
        .lines()
        .skip_while(|line| !line.contains("modules compiled"))
        .filter_map(|line| line.split_whitespace().next())
        .filter(|word| !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .collect();
    assert!(modules.len() > 50, "the index parsed to {modules:?}");
    for module in modules {
        assert!(
            text.contains(&format!("# Connector `{module}`")),
            "`donat help all` skipped `{module}`"
        );
    }
    for capability in ["local.document", "local.echo"] {
        assert!(
            text.contains(&format!("# Capability `{capability}`")),
            "`donat help all` skipped `{capability}`"
        );
    }
}

/// Start the engine against a database that is never reached: every refusal
/// asserted below happens while the configuration is read, before a
/// connection is opened.
fn refused_boot(environment: &[(&str, &str)]) -> String {
    let mut command = donat();
    // Whatever login configuration this machine has must not leak into the
    // case: each one names exactly the variables it is about.
    for (name, _) in std::env::vars() {
        if name.starts_with("DONAT_AUTH_")
            || name.starts_with("DONAT_SSO_")
            || name.starts_with("DONAT_OIDC")
            || name == "DONAT_GRAPHQL_JWT_SECRET"
            || name == "DONAT_GRAPHQL_AUTH_HOOK"
            || name == "DONAT_GRAPHQL_UNAUTHORIZED_ROLE"
        {
            command.env_remove(name);
        }
    }
    let output = command
        .args([
            "--database-url",
            "postgresql://nobody@127.0.0.1:1/never-reached",
        ])
        .envs(environment.iter().copied())
        .output()
        .expect("donat binary starts");
    assert!(
        !output.status.success(),
        "the engine started with {environment:?}"
    );
    stderr(&output)
}

const SESSION_KEY: &str = "cli-test-session-signing-key-0123456789abcdef";

/// A deployment still configured for the login this engine no longer has is
/// told so by name, and told what replaced it — not started without a login.
#[test]
fn variables_of_the_removed_login_stop_the_boot_by_name() {
    let complaint = refused_boot(&[
        ("DONAT_OIDC_CLIENT_ID", "panel"),
        ("DONAT_OIDC", "{}"),
        ("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous"),
    ]);
    assert!(
        complaint.contains("DONAT_OIDC, DONAT_OIDC_CLIENT_ID are set"),
        "{complaint}"
    );
    assert!(complaint.contains("DONAT_AUTH_SESSION_KEY"), "{complaint}");
}

/// One key, one issuer: the key that signs the engine's sessions is not
/// accepted as an outside issuer's too, where a session would be verified
/// without being checked against its row.
#[test]
fn the_session_key_configured_as_an_outside_issuers_stops_the_boot() {
    let outside = format!(r#"{{"type":"HS256","key":"{SESSION_KEY}"}}"#);
    let complaint = refused_boot(&[
        ("DONAT_AUTH_PUBLIC_URL", "https://app.example.com"),
        ("DONAT_AUTH_SESSION_KEY", SESSION_KEY),
        ("DONAT_GRAPHQL_JWT_SECRET", &outside),
    ]);
    assert!(
        complaint.contains("two issuers and need two keys"),
        "{complaint}"
    );
    assert!(!complaint.contains(SESSION_KEY), "the key is never echoed");
}

/// A login configuration the engine cannot honour stops the boot, naming the
/// variable and never its value.
#[test]
fn an_unusable_login_configuration_stops_the_boot_by_name() {
    for (environment, named) in [
        (
            vec![
                ("DONAT_AUTH_PUBLIC_URL", "https://app.example.com"),
                ("DONAT_AUTH_SESSION_KEY", "too-short"),
            ],
            "DONAT_AUTH_SESSION_KEY",
        ),
        (
            vec![("DONAT_AUTH_SESSION_KEY", SESSION_KEY)],
            "DONAT_AUTH_PUBLIC_URL",
        ),
        (
            vec![("DONAT_SSO_DEFAULT_ROLE", "viewer")],
            "DONAT_SSO_DEFAULT_ROLE",
        ),
        (
            vec![
                ("DONAT_AUTH_PUBLIC_URL", "https://app.example.com"),
                ("DONAT_AUTH_SESSION_KEY", SESSION_KEY),
                ("DONAT_SSO_GENERIC_CLIENT_ID", "client"),
                (
                    "DONAT_SSO_GENERIC_AUTHORIZATION_ENDPOINT",
                    "https://idp.example.com/authorize",
                ),
                (
                    "DONAT_SSO_GENERIC_TOKEN_ENDPOINT",
                    "http://idp.example.com/token",
                ),
                (
                    "DONAT_SSO_GENERIC_USERINFO_ENDPOINT",
                    "https://idp.example.com/userinfo",
                ),
            ],
            "DONAT_SSO_GENERIC_TOKEN_ENDPOINT must be https",
        ),
    ] {
        let complaint = refused_boot(&environment);
        assert!(complaint.contains(named), "{environment:?}: {complaint}");
        assert!(!complaint.contains("too-short"), "{complaint}");
    }
}
