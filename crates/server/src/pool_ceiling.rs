//! A bound on what a declaration may ask of its database connection.
//!
//! `pool_settings` is the metadata's: `max_connections` and
//! `statement_timeout` are declared beside the source, and a self-hosted
//! deployment is right to set them. A host serving declarations it did not
//! write gave the pod a Postgres role with a connection limit and a
//! statement timeout chosen from a plan; a declaration that asks for five
//! thousand connections, or for no timeout at all, is asking past that.
//!
//! `DONAT_POOL_MAX_CONNECTIONS_CEILING` names the most a declaration may ask
//! for. With it set, `validate` and `serve` refuse — in the same words,
//! naming the path — a `max_connections` above it and a `statement_timeout`
//! of `0`. Without the variable nothing changes.

use donat_metadata::Metadata;

/// The environment variable that names the ceiling.
pub const VARIABLE: &str = "DONAT_POOL_MAX_CONNECTIONS_CEILING";

/// The ceiling the environment declares: `Ok(None)` when it declares none.
pub fn ceiling_from_env(read: &dyn Fn(&str) -> Option<String>) -> Result<Option<u64>, String> {
    let Some(raw) = read(VARIABLE) else {
        return Ok(None);
    };
    match raw.trim().parse::<u64>() {
        Ok(ceiling) if ceiling > 0 => Ok(Some(ceiling)),
        _ => Err(format!(
            "{VARIABLE}={raw:?} is not a positive number of connections"
        )),
    }
}

/// Everything in `metadata` that asks past `ceiling`, one line each.
pub fn problems(metadata: &Metadata, ceiling: u64) -> Vec<String> {
    let mut problems = Vec::new();
    for (index, source) in metadata.sources.iter().enumerate() {
        let Some(settings) = source
            .configuration
            .connection_info
            .as_ref()
            .and_then(|connection| connection.pool_settings.as_ref())
            .and_then(serde_json::Value::as_object)
        else {
            continue;
        };
        let path = format!("sources[{index}].configuration.connection_info.pool_settings");
        if let Some(asked) = settings
            .get("max_connections")
            .and_then(serde_json::Value::as_u64)
            && asked > ceiling
        {
            problems.push(format!(
                "{path}.max_connections is {asked}, above {VARIABLE}={ceiling}: a declaration \
                 cannot exceed the connections its database role was given"
            ));
        }
        if settings
            .get("statement_timeout")
            .and_then(serde_json::Value::as_u64)
            == Some(0)
        {
            problems.push(format!(
                "{path}.statement_timeout is 0; under {VARIABLE} a statement timeout is never \
                 disabled"
            ));
        }
    }
    problems
}

/// `validate`'s and `serve`'s shared reading of the process environment.
pub fn problems_from_env(metadata: &Metadata) -> Vec<String> {
    match ceiling_from_env(&|name| std::env::var(name).ok()) {
        Err(problem) => vec![problem],
        Ok(None) => Vec::new(),
        Ok(Some(ceiling)) => problems(metadata, ceiling),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn metadata(pool_settings: serde_json::Value) -> Metadata {
        serde_json::from_value(json!({
            "version": 3,
            "sources": [{
                "name": "default",
                "kind": "postgres",
                "configuration": {
                    "connection_info": {
                        "database_url": { "from_env": "DONAT_DATABASE_URL" },
                        "pool_settings": pool_settings
                    }
                },
                "tables": []
            }]
        }))
        .expect("metadata parses")
    }

    #[test]
    fn the_ceiling_is_a_positive_number_or_absent() {
        assert_eq!(ceiling_from_env(&|_| None), Ok(None));
        let read =
            |value: &'static str| move |name: &str| (name == VARIABLE).then(|| value.to_owned());
        assert_eq!(ceiling_from_env(&read(" 20 ")), Ok(Some(20)));
        assert!(ceiling_from_env(&read("0")).is_err());
        assert!(ceiling_from_env(&read("many")).is_err());
    }

    #[test]
    fn a_declaration_within_the_ceiling_passes_and_one_past_it_is_named() {
        assert!(
            problems(
                &metadata(json!({ "max_connections": 20, "statement_timeout": 30 })),
                20
            )
            .is_empty()
        );
        assert!(problems(&metadata(json!({})), 20).is_empty());
        assert_eq!(
            problems(
                &metadata(json!({ "max_connections": 5000, "statement_timeout": 0 })),
                20
            ),
            vec![
                "sources[0].configuration.connection_info.pool_settings.max_connections is 5000, \
                 above DONAT_POOL_MAX_CONNECTIONS_CEILING=20: a declaration cannot exceed the \
                 connections its database role was given"
                    .to_owned(),
                "sources[0].configuration.connection_info.pool_settings.statement_timeout is 0; \
                 under DONAT_POOL_MAX_CONNECTIONS_CEILING a statement timeout is never disabled"
                    .to_owned(),
            ]
        );
    }
}
