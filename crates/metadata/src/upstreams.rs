//! A company's existing MCP servers, published through donat tool by tool
//! (spec 021, ADR api-surfaces/028).
//!
//! `mcp.yaml`'s `upstreams:` names an MCP server by address and publishes
//! chosen tools of it, under names of its own, to the roles it names. What a
//! published tool says and accepts is not read from the upstream while the
//! engine serves: `donat mcp pin` writes it once into
//! `mcp_upstreams/<upstream>.yaml`, the deployment reviews and commits that
//! file, and the engine serves exactly what it says — a description is text a
//! model obeys, so every word served was in a pull request.
//!
//! The engine calls an upstream as an MCP client with a credential the
//! deployment declared, never with the caller's donat session.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::LoadError;

/// The directory beside `mcp.yaml` that holds one pinned catalog per upstream.
pub const PIN_DIR: &str = "mcp_upstreams";
pub const DEFAULT_TIMEOUT_SECONDS: u32 = 30;
pub const DEFAULT_MAX_RESULT_BYTES: u32 = 1_048_576;
pub const DEFAULT_MAX_CONCURRENT: u32 = 16;

fn default_timeout() -> u32 {
    DEFAULT_TIMEOUT_SECONDS
}
fn default_max_result() -> u32 {
    DEFAULT_MAX_RESULT_BYTES
}
fn default_concurrency() -> u32 {
    DEFAULT_MAX_CONCURRENT
}

/// The engine's tool that says which company MCP servers a role reaches
/// through the gateway, listed to a role given at least one of their tools.
pub const DESCRIBE_UPSTREAMS: &str = "describe_upstreams";

/// One MCP server a deployment publishes tools of.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct McpUpstream {
    pub name: String,
    pub url: String,
    pub transport: UpstreamTransport,
    pub credential: UpstreamCredential,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u32,
    #[serde(default = "default_max_result")]
    pub max_result_bytes: u32,
    #[serde(default = "default_concurrency")]
    pub max_concurrent: u32,
    #[serde(default)]
    pub tools: Vec<McpUpstreamTool>,
    /// What `mcp_upstreams/<name>.yaml` pinned, read beside `mcp.yaml`.
    #[serde(skip)]
    pub pin: Option<UpstreamPin>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamTransport {
    StreamableHttp,
}

/// How the engine authenticates to the upstream: nothing, or a header whose
/// value comes from the environment. Never the caller's session.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum UpstreamCredential {
    /// `credential: none`.
    Word(CredentialWord),
    /// `credential: { header: { name, scheme?, value_from_env } }`.
    Header(HeaderCredential),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialWord {
    None,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HeaderCredential {
    pub header: UpstreamHeader,
}

impl UpstreamCredential {
    /// The header the engine authenticates with, when there is one.
    pub fn header(&self) -> Option<&UpstreamHeader> {
        match self {
            UpstreamCredential::Word(CredentialWord::None) => None,
            UpstreamCredential::Header(credential) => Some(&credential.header),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamHeader {
    pub name: String,
    #[serde(default)]
    pub scheme: Option<String>,
    pub value_from_env: String,
}

/// One tool of the upstream, published under a name of the deployment's.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct McpUpstreamTool {
    /// The upstream's own tool name, verbatim.
    pub upstream: String,
    /// The published name.
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Replaces the pinned description when given.
    #[serde(default)]
    pub description: Option<String>,
    /// The analyst vouches that the tool only reads.
    #[serde(default)]
    pub reads_only: bool,
    #[serde(default)]
    pub permissions: Vec<String>,
    /// Every call waits for a second person (`approval: { by }`); a call of
    /// an upstream tool is judged by no condition, as it has no typed
    /// arguments a rule could read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<crate::types::McpApproval>,
}

/// What `donat mcp pin` read from the upstream, for the tools the deployment
/// publishes.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamPin {
    pub upstream: String,
    pub url: String,
    pub pinned_at: String,
    pub protocol_version: String,
    #[serde(default)]
    pub server: Option<PinnedServer>,
    #[serde(default)]
    pub tools: Vec<PinnedTool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedServer {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedTool {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub input_schema: serde_json::Value,
}

impl McpUpstream {
    /// The pinned definition of the upstream tool `upstream`.
    pub fn pinned(&self, upstream: &str) -> Option<&PinnedTool> {
        self.pin
            .as_ref()?
            .tools
            .iter()
            .find(|tool| tool.name == upstream)
    }
}

/// Read the pinned catalog of every upstream from `<dir>/mcp_upstreams/`.
pub(crate) fn load_pins(dir: &Path, upstreams: &mut [McpUpstream]) -> Result<(), LoadError> {
    for upstream in upstreams.iter_mut() {
        let path = dir.join(PIN_DIR).join(format!("{}.yaml", upstream.name));
        if !path.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|source| LoadError::Io {
            path: path.clone(),
            source,
        })?;
        let pin: UpstreamPin = serde_yaml::from_str(&text).map_err(|source| LoadError::Yaml {
            path: path.clone(),
            source,
        })?;
        upstream.pin = Some(pin);
    }
    Ok(())
}

/// Whether `name` may name an upstream: `[a-z][a-z0-9_]{0,31}`.
fn is_upstream_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 32
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

/// An upstream's address: https, or http for a loopback host only; no user,
/// query or fragment. It is deploy-time configuration, never a caller's.
pub fn check_url(url: &str) -> Result<(), String> {
    let refuse = || {
        format!(
            "url `{url}` must be https (or http for localhost), with no user, query or fragment"
        )
    };
    let (scheme, rest) = url.split_once("://").ok_or_else(refuse)?;
    if rest.contains(['?', '#', '@']) || rest.is_empty() {
        return Err(refuse());
    }
    let host = rest.split('/').next().unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(host, port)| {
        if port.bytes().all(|b| b.is_ascii_digit()) {
            host
        } else {
            rest
        }
    });
    match scheme {
        "https" => Ok(()),
        "http" if matches!(host, "localhost" | "[::1]") || host.starts_with("127.") => Ok(()),
        _ => Err(refuse()),
    }
}

/// A pinned or declared text a reviewer could not read as it is: refused.
fn visible(what: &str, text: &str) -> Result<(), String> {
    if text.chars().any(|ch| {
        crate::knowledge::is_hidden_format_character(ch)
            || (ch.is_control() && ch != '\n' && ch != '\t')
    }) {
        return Err(format!(
            "{what} contains a control, bidirectional or invisible character"
        ));
    }
    Ok(())
}

/// What is decided about `upstreams:` while `mcp.yaml` is read. `names` holds
/// the published tool names already taken.
pub(crate) fn validate_upstreams(
    upstreams: &[McpUpstream],
    names: &mut HashSet<String>,
) -> Result<(), String> {
    let mut upstream_names = HashSet::new();
    for upstream in upstreams {
        let at = format!("upstreams[{}]", upstream.name);
        if !is_upstream_name(&upstream.name) {
            return Err(format!(
                "upstream name `{}` must be a lower-case letter, then letters, digits or '_', at most 32",
                upstream.name
            ));
        }
        if !upstream_names.insert(upstream.name.as_str()) {
            return Err(format!("upstream `{}` is declared twice", upstream.name));
        }
        check_url(&upstream.url).map_err(|message| format!("{at}: {message}"))?;
        if !(1..=120).contains(&upstream.timeout_seconds) {
            return Err(format!("{at}: timeout_seconds must be 1 to 120"));
        }
        if !(1024..=DEFAULT_MAX_RESULT_BYTES).contains(&upstream.max_result_bytes) {
            return Err(format!("{at}: max_result_bytes must be 1024 to 1048576"));
        }
        if !(1..=256).contains(&upstream.max_concurrent) {
            return Err(format!("{at}: max_concurrent must be 1 to 256"));
        }
        if let Some(header) = upstream.credential.header()
            && (header.name.is_empty()
                || !header
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || header.value_from_env.is_empty())
        {
            return Err(format!(
                "{at}: credential.header names a header (letters, digits, '-') and the variable its value is read from"
            ));
        }
        if upstream.tools.is_empty() {
            return Err(format!("{at} publishes no tool"));
        }
        let Some(pin) = &upstream.pin else {
            return Err(format!(
                "{at} has no pinned catalog: run `donat mcp pin --upstream {}` and commit {PIN_DIR}/{}.yaml",
                upstream.name, upstream.name
            ));
        };
        if pin.upstream != upstream.name || pin.url != upstream.url {
            return Err(format!(
                "{PIN_DIR}/{}.yaml was pinned for another upstream or address: pin it again",
                upstream.name
            ));
        }
        for tool in &upstream.tools {
            let tool_at = format!("{at}.tools[{}]", tool.name);
            if tool.name.is_empty()
                || !tool
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Err(format!(
                    "{tool_at}: a published name is letters, digits and '_'"
                ));
            }
            crate::loader::reserved_tool_name(&tool.name)?;
            if !names.insert(tool.name.clone()) {
                return Err(format!("duplicate tool name '{}'", tool.name));
            }
            if tool.permissions.is_empty() {
                return Err(format!("{tool_at} must declare at least one role"));
            }
            let Some(pinned) = upstream.pinned(&tool.upstream) else {
                return Err(format!(
                    "{tool_at}: `{}` is not in {PIN_DIR}/{}.yaml: pin it again",
                    tool.upstream, upstream.name
                ));
            };
            if !pinned.input_schema.is_object() {
                return Err(format!(
                    "{tool_at}: the pinned input schema is not an object"
                ));
            }
            for (what, text) in [
                ("the description", tool.description.as_deref()),
                ("the pinned description", pinned.description.as_deref()),
                ("the title", tool.title.as_deref()),
            ] {
                if let Some(text) = text {
                    visible(&format!("{tool_at}: {what}"), text)?;
                }
            }
            visible(
                &format!("{tool_at}: the pinned input schema"),
                &pinned.input_schema.to_string(),
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_https_or_loopback_http() {
        assert!(check_url("https://mcp.example.com/v1/mcp").is_ok());
        assert!(check_url("http://localhost:8931/mcp").is_ok());
        assert!(check_url("http://127.0.0.1:9000/mcp").is_ok());
        assert!(check_url("http://mcp.example.com/mcp").is_err());
        assert!(check_url("https://user:pw@mcp.example.com/mcp").is_err());
        assert!(check_url("https://mcp.example.com/mcp?x=1").is_err());
        assert!(check_url("ftp://mcp.example.com").is_err());
    }

    #[test]
    fn upstream_names_are_short_lower_case_words() {
        assert!(is_upstream_name("jira"));
        assert!(is_upstream_name("wiki_2"));
        assert!(!is_upstream_name("Jira"));
        assert!(!is_upstream_name("2wiki"));
        assert!(!is_upstream_name(""));
    }
}

#[cfg(test)]
mod load_tests {
    fn deployment(mcp: &str, pin: Option<&str>) -> String {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "donat_upstreams_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("mcp_upstreams")).unwrap();
        std::fs::write(root.join("version.yaml"), "version: 3\n").unwrap();
        std::fs::create_dir_all(root.join("databases")).unwrap();
        std::fs::write(
            root.join("databases/databases.yaml"),
            "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables:\n    - table: { schema: public, name: pet }\n      select_permissions:\n        - role: staff\n          permission: { columns: '*', filter: {} }\n",
        )
        .unwrap();
        std::fs::write(root.join("mcp.yaml"), mcp).unwrap();
        if let Some(pin) = pin {
            std::fs::write(root.join("mcp_upstreams/jira.yaml"), pin).unwrap();
        }
        match crate::load_metadata_dir(&root) {
            Ok(_) => "loaded".to_string(),
            Err(error) => error.to_string(),
        }
    }

    const MCP: &str = "upstreams:\n  - name: jira\n    url: https://mcp.example.com/mcp\n    transport: streamable_http\n    credential: none\n    tools:\n      - { upstream: searchIssues, name: jira_search, permissions: [staff] }\n";
    const PIN: &str = "upstream: jira\nurl: https://mcp.example.com/mcp\npinned_at: 2026-11-29T00:00:00Z\nprotocol_version: 2025-06-18\ntools:\n  - name: searchIssues\n    description: Search issues.\n    input_schema: { type: object }\n";

    #[test]
    fn an_upstream_is_served_only_as_it_was_pinned() {
        assert_eq!(deployment(MCP, Some(PIN)), "loaded");
        let said = deployment(MCP, None);
        assert!(
            said.contains("has no pinned catalog: run `donat mcp pin --upstream jira`"),
            "{said}"
        );
        let said = deployment(MCP, Some(&PIN.replace("searchIssues", "listIssues")));
        assert!(
            said.contains("`searchIssues` is not in mcp_upstreams/jira.yaml"),
            "{said}"
        );
        let said = deployment(
            MCP,
            Some(&PIN.replace("mcp.example.com", "other.example.com")),
        );
        assert!(
            said.contains("was pinned for another upstream or address"),
            "{said}"
        );
        let hidden = PIN.replace(
            "description: Search issues.",
            "description: \"Search \\u202Eissues.\"",
        );
        let said = deployment(MCP, Some(&hidden));
        assert!(
            said.contains("contains a control, bidirectional or invisible character"),
            "{said}"
        );
        let said = deployment(
            &MCP.replace("https://", "http://"),
            Some(&PIN.replace("https://", "http://")),
        );
        assert!(
            said.contains("must be https (or http for localhost)"),
            "{said}"
        );
        let said = deployment(
            &MCP.replace("name: jira_search", "name: list_calls"),
            Some(PIN),
        );
        assert!(
            said.contains("reserved for the engine's journal tools"),
            "{said}"
        );
    }

    #[test]
    fn an_upstream_tool_waits_for_approval_without_a_condition() {
        // A role that decides, declared by a permission.
        let with_manager = |mcp: &str| {
            mcp.replace(
                "permissions: [staff] }",
                "permissions: [staff], approval: { by: [staff] } }",
            )
        };
        // The only approver is the requester's own role: never approvable.
        let said = deployment(&with_manager(MCP), Some(PIN));
        assert!(said.contains("could never be approved"), "{said}");
        let conditional = MCP.replace(
            "permissions: [staff] }",
            "permissions: [staff], approval: { by: [staff], when: { rule: big, with: {} } } }",
        );
        let said = deployment(&conditional, Some(PIN));
        assert!(
            said.contains("upstream tool `jira_search`: approval.when is judged over a saved query's typed variables"),
            "{said}"
        );
        let twice = MCP.replace(
            "      - { upstream: searchIssues, name: jira_search, permissions: [staff] }\n",
            "      - { upstream: searchIssues, name: jira_search, permissions: [staff], approval: { by: [boss] } }\n      - { upstream: searchIssues, name: jira_search_free, permissions: [staff] }\n",
        );
        let said = deployment(&twice, Some(PIN));
        assert!(
            said.contains("a call could go round the approval"),
            "{said}"
        );
        let empty = MCP.replace(
            "permissions: [staff] }",
            "permissions: [staff], approval: { by: [] } }",
        );
        assert!(deployment(&empty, Some(PIN)).contains("approval.by must name at least one role"));
    }
}
