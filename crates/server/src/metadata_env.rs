//! What a declaration may name in the environment.
//!
//! A deployment that serves metadata it wrote trusts every `value_from_env`
//! in it. A host that serves metadata somebody else wrote cannot: a request
//! header declared as `value_from_env: DONAT_AUTH_SESSION_KEY` would hand the
//! engine's own signing key to whatever address the declaration names, and a
//! second source declared with a literal connection string would reach any
//! database the pod can route to.
//!
//! `DONAT_METADATA_ENV_PREFIX` names the one prefix a declaration may read —
//! `APP_`, say. With it set, `validate` and `serve` refuse, in the same words,
//! a metadata directory that names a variable outside the prefix anywhere a
//! declaration can name one, or that spells a connection string out. The
//! deployment's own database (`DONAT_DATABASE_URL`,
//! `DONAT_GRAPHQL_DATABASE_URL`) stays reachable through `from_env`: the host
//! gave this engine that database on purpose.
//!
//! Without the variable nothing changes; a self-hosted deployment keeps
//! reading what it likes. See `knowledgebase/platform/decisions/008-*`.

use donat_metadata::Metadata;
use serde_json::Value;

/// The environment variable that names the prefix.
pub const VARIABLE: &str = "DONAT_METADATA_ENV_PREFIX";

/// The variables a database source may name whatever the prefix: this
/// deployment's own database, as the engine itself reads it.
const DATABASE_VARIABLES: [&str; 2] = ["DONAT_DATABASE_URL", "DONAT_GRAPHQL_DATABASE_URL"];

/// The keys under which metadata names an environment variable.
const ENV_KEYS: [&str; 4] = [
    "value_from_env",
    "webhook_from_env",
    "url_from_env",
    "from_env",
];

/// What metadata may read, once the deployment has said so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    prefix: String,
}

impl Scope {
    /// The scope the environment declares: `Ok(None)` when it declares none.
    ///
    /// A prefix is upper-case letters, digits and underscores, ends in an
    /// underscore so that `APP_` cannot admit `APPLE`, and is never one of the
    /// engine's own — `DONAT_` would admit exactly what the setting exists to
    /// keep out.
    pub fn from_env(read: &dyn Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let Some(raw) = read(VARIABLE) else {
            return Ok(None);
        };
        let prefix = raw.trim();
        if prefix.is_empty() {
            return Err(format!(
                "{VARIABLE} is set but empty; unset it, or name a prefix such as `APP_`"
            ));
        }
        let well_formed = prefix.ends_with('_')
            && prefix
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase())
            && prefix
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !well_formed {
            return Err(format!(
                "{VARIABLE}=`{prefix}` is not a prefix: upper-case letters, digits and \
                 underscores, ending in an underscore, such as `APP_`"
            ));
        }
        if "DONAT_".starts_with(prefix) || prefix.starts_with("DONAT_") {
            return Err(format!(
                "{VARIABLE}=`{prefix}` would admit the engine's own variables; a declaration's \
                 prefix is never `DONAT_` or a prefix of it"
            ));
        }
        Ok(Some(Self {
            prefix: prefix.to_owned(),
        }))
    }

    /// The prefix as declared.
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// Everything in `metadata` that reaches outside the scope, one line each,
    /// in the words `validate` prints and `serve` refuses with.
    pub fn problems(&self, metadata: &Metadata) -> Vec<String> {
        let declared = match serde_json::to_value(metadata) {
            Ok(value) => value,
            Err(error) => return vec![format!("metadata could not be inspected: {error}")],
        };
        let mut problems = Vec::new();
        self.walk(&declared, "", None, &mut problems);
        problems
    }

    fn admits(&self, name: &str) -> bool {
        name.starts_with(&self.prefix)
    }

    fn walk(&self, value: &Value, path: &str, parent_key: Option<&str>, out: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                for (key, child) in object {
                    let child_path = if path.is_empty() {
                        key.clone()
                    } else {
                        format!("{path}.{key}")
                    };
                    match child {
                        Value::String(name) if ENV_KEYS.contains(&key.as_str()) => {
                            let own_database = key == "from_env"
                                && parent_key == Some("database_url")
                                && DATABASE_VARIABLES.contains(&name.as_str());
                            if !own_database && !self.admits(name) {
                                out.push(self.outside(&child_path, name));
                            }
                        }
                        Value::String(_) if key == "database_url" => {
                            out.push(format!(
                                "{child_path} is a literal connection string; under {VARIABLE} a \
                                 database is reached through `from_env` only"
                            ));
                        }
                        Value::String(text) => {
                            for name in templated_names(text) {
                                if !self.admits(name) {
                                    out.push(self.outside(&child_path, name));
                                }
                            }
                        }
                        other => self.walk(other, &child_path, Some(key), out),
                    }
                }
            }
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    self.walk(item, &format!("{path}[{index}]"), parent_key, out);
                }
            }
            _ => {}
        }
    }

    fn outside(&self, path: &str, name: &str) -> String {
        format!(
            "{path} names environment variable `{name}`, which is outside {VARIABLE}=`{}`: a \
             declaration served under a prefix reads its own variables only",
            self.prefix
        )
    }
}

/// The variables a string names by template: `{{NAME}}` in a URL, and
/// `getEnvironmentVariable("NAME")` in a connection string.
fn templated_names(text: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                let name = after[..end].trim();
                if !name.is_empty() {
                    names.push(name);
                }
                rest = &after[end + 2..];
            }
            None => break,
        }
    }
    let mut rest = text;
    while let Some(start) = rest.find("getEnvironmentVariable(") {
        let after = &rest[start + "getEnvironmentVariable(".len()..];
        match after.find(')') {
            Some(end) => {
                let name = after[..end].trim().trim_matches(['"', '\'']);
                if !name.is_empty() {
                    names.push(name);
                }
                rest = &after[end + 1..];
            }
            None => break,
        }
    }
    names
}

/// `validate`'s and `serve`'s shared reading of the process environment:
/// the scope's problems with `metadata`, or the one problem with the scope.
pub fn problems_from_env(metadata: &Metadata) -> Vec<String> {
    match Scope::from_env(&|name| std::env::var(name).ok()) {
        Err(problem) => vec![problem],
        Ok(None) => Vec::new(),
        Ok(Some(scope)) => scope.problems(metadata),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scope(prefix: &str) -> Scope {
        Scope::from_env(&|name| (name == VARIABLE).then(|| prefix.to_owned()))
            .expect("a well-formed prefix")
            .expect("a prefix")
    }

    fn metadata(extra: serde_json::Value) -> Metadata {
        let mut document = json!({
            "version": 3,
            "sources": [{
                "name": "default",
                "kind": "postgres",
                "configuration": {
                    "connection_info": {
                        "database_url": { "from_env": "DONAT_GRAPHQL_DATABASE_URL" }
                    }
                },
                "tables": []
            }]
        });
        if let (Some(target), Some(source)) = (document.as_object_mut(), extra.as_object()) {
            for (key, value) in source {
                target.insert(key.clone(), value.clone());
            }
        }
        serde_json::from_value(document).expect("metadata parses")
    }

    #[test]
    fn no_variable_means_no_scope() {
        assert_eq!(Scope::from_env(&|_| None), Ok(None));
    }

    #[test]
    fn a_prefix_is_upper_case_and_ends_in_an_underscore_and_is_not_the_engines() {
        for bad in ["", "app_", "APP", "1APP_", "APP-", "DONAT_", "DONAT_APP_"] {
            let read = |name: &str| (name == VARIABLE).then(|| bad.to_owned());
            assert!(
                Scope::from_env(&read).is_err(),
                "`{bad}` must be refused as a prefix"
            );
        }
        assert_eq!(scope("APP_").prefix(), "APP_");
        assert_eq!(scope("ACME_V2_").prefix(), "ACME_V2_");
    }

    #[test]
    fn the_deployments_own_database_is_in_scope_and_a_literal_one_is_not() {
        let own = metadata(json!({}));
        assert!(scope("APP_").problems(&own).is_empty());

        let literal = metadata(json!({
            "sources": [{
                "name": "default",
                "kind": "postgres",
                "configuration": {
                    "connection_info": { "database_url": "postgres://cp:secret@pgbouncer/control_plane" }
                },
                "tables": []
            }]
        }));
        let problems = scope("APP_").problems(&literal);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with(
                "sources[0].configuration.connection_info.database_url is a literal connection string"
            ),
            "{problems:?}"
        );

        let elsewhere = metadata(json!({
            "sources": [{
                "name": "default",
                "kind": "postgres",
                "configuration": {
                    "connection_info": { "database_url": { "from_env": "DONAT_AUTH_SESSION_KEY" } }
                },
                "tables": []
            }]
        }));
        let problems = scope("APP_").problems(&elsewhere);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("names environment variable `DONAT_AUTH_SESSION_KEY`"),
            "{problems:?}"
        );
    }

    #[test]
    fn an_action_header_outside_the_prefix_is_named_with_its_path() {
        let md = metadata(json!({
            "actions": [{
                "name": "notify",
                "definition": {
                    "handler": "https://hooks.example.com/notify",
                    "headers": [
                        { "name": "X-Key", "value_from_env": "APP_HOOK_KEY" },
                        { "name": "X-Session-Key", "value_from_env": "DONAT_AUTH_SESSION_KEY" }
                    ]
                }
            }]
        }));
        let problems = scope("APP_").problems(&md);
        assert_eq!(
            problems,
            vec![
                "actions[0].definition.headers[1].value_from_env names environment variable \
                 `DONAT_AUTH_SESSION_KEY`, which is outside DONAT_METADATA_ENV_PREFIX=`APP_`: a \
                 declaration served under a prefix reads its own variables only"
                    .to_owned()
            ]
        );
    }

    #[test]
    fn templates_in_strings_are_read_too() {
        assert_eq!(
            templated_names("{{DONAT_TEST_REMOTE_URL}}/graphql?x={{ APP_X }}"),
            vec!["DONAT_TEST_REMOTE_URL", "APP_X"]
        );
        assert_eq!(
            templated_names(r#"{"url": getEnvironmentVariable("DONAT_CH_URL")}"#),
            vec!["DONAT_CH_URL"]
        );
        assert!(templated_names("plain {{ unterminated").is_empty());
    }
}
