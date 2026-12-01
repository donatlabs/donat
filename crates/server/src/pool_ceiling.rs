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

/// The statement timeout a declaration may not exceed: the deployment's own
/// default (`DONAT_PG_STATEMENT_TIMEOUT_SECONDS`, 30 when unset).
fn timeout_ceiling(read: &dyn Fn(&str) -> Option<String>) -> u64 {
    read("DONAT_PG_STATEMENT_TIMEOUT_SECONDS")
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .unwrap_or(30)
}

/// Everything in `metadata` that asks past `ceiling`, one line each.
///
/// What is counted is what the engine will open, not what is written: a
/// Postgres source that declares no size gets the default pool, and every
/// source gets a pool of its own, so the sum across sources is what the
/// database role must hold.
///
/// A source whose address is a variable under the declaration's own prefix
/// (`own_prefix`, `DONAT_METADATA_ENV_PREFIX`) is a database the
/// declaration's owner connected — another server, another role — and is
/// left out of that sum; its own size and timeout are still bounded.
pub fn problems(
    metadata: &Metadata,
    ceiling: u64,
    timeout_ceiling: u64,
    default_pool: u64,
    own_prefix: Option<&str>,
) -> Vec<String> {
    let mut problems = Vec::new();
    let mut total = 0u64;
    let mut pools = 0usize;
    for (index, source) in metadata.sources.iter().enumerate() {
        if !matches!(source.kind, donat_metadata::SourceKind::Postgres) {
            continue;
        }
        let settings = source
            .configuration
            .connection_info
            .as_ref()
            .and_then(|connection| connection.pool_settings.as_ref())
            .and_then(serde_json::Value::as_object);
        let path = format!("sources[{index}].configuration.connection_info.pool_settings");
        let asked = settings
            .and_then(|settings| settings.get("max_connections"))
            .and_then(serde_json::Value::as_u64)
            .filter(|asked| *asked > 0)
            .unwrap_or(default_pool);
        // Never the deployment's own source: whatever variable names its
        // address, its pool is the role's.
        let their_own = source.name != "default"
            && own_prefix.is_some_and(|prefix| {
            source
                .configuration
                .connection_info
                .as_ref()
                .is_some_and(|connection| {
                    matches!(&connection.database_url,
                        donat_metadata::DatabaseUrl::FromEnv { from_env } if from_env.starts_with(prefix))
                })
        });
        if !their_own {
            total = total.saturating_add(asked);
            pools += 1;
        }
        if asked > ceiling {
            problems.push(format!(
                "{path}.max_connections is {asked}, above {VARIABLE}={ceiling}: a declaration \
                 cannot exceed the connections its database role was given"
            ));
        }
        match settings
            .and_then(|settings| settings.get("statement_timeout"))
            .and_then(serde_json::Value::as_u64)
        {
            Some(0) => problems.push(format!(
                "{path}.statement_timeout is 0; under {VARIABLE} a statement timeout is never \
                 disabled"
            )),
            Some(seconds) if seconds > timeout_ceiling => problems.push(format!(
                "{path}.statement_timeout is {seconds} seconds, above the deployment's \
                 {timeout_ceiling}; under {VARIABLE} a declaration may shorten the timeout, \
                 never lengthen it"
            )),
            _ => {}
        }
    }
    if pools > 1 && total > ceiling && problems.iter().all(|p| !p.contains("max_connections is")) {
        problems.push(format!(
            "{pools} Postgres sources open {total} connections between them, above \
             {VARIABLE}={ceiling}: each source has a pool of its own, and together they \
             cannot exceed what the database role was given"
        ));
    }
    problems
}

/// `validate`'s and `serve`'s shared reading of the process environment.
pub fn problems_from_env(metadata: &Metadata) -> Vec<String> {
    match ceiling_from_env(&|name| std::env::var(name).ok()) {
        Err(problem) => vec![problem],
        Ok(None) => Vec::new(),
        Ok(Some(ceiling)) => {
            let read = |name: &str| std::env::var(name).ok();
            let default_pool = crate::state::default_max_connections() as u64;
            let scope = crate::metadata_env::Scope::from_env(&read).ok().flatten();
            problems(
                metadata,
                ceiling,
                timeout_ceiling(&read),
                default_pool,
                scope.as_ref().map(|scope| scope.prefix()),
            )
        }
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
                20,
                30,
                16,
                None
            )
            .is_empty()
        );
        assert!(problems(&metadata(json!({})), 20, 30, 16, None).is_empty());
        assert_eq!(
            problems(
                &metadata(json!({ "max_connections": 5000, "statement_timeout": 0 })),
                20,
                30,
                16,
                None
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

    #[test]
    fn an_undeclared_pool_counts_as_the_default_and_a_long_timeout_is_refused() {
        // No size declared: the default pool, which here exceeds the ceiling.
        let problems_found = problems(&metadata(json!({})), 8, 30, 16, None);
        assert_eq!(problems_found.len(), 1, "{problems_found:?}");
        assert!(
            problems_found[0].contains("max_connections is 16, above"),
            "{problems_found:?}"
        );
        // A timeout longer than the deployment's.
        let long = problems(
            &metadata(json!({ "statement_timeout": 4_000_000 })),
            20,
            30,
            16,
            None,
        );
        assert!(
            long[0].contains("4000000 seconds, above the deployment's 30"),
            "{long:?}"
        );
    }

    #[test]
    fn several_sources_are_counted_together() {
        let two: Metadata = serde_json::from_value(json!({
            "version": 3,
            "sources": [
                { "name": "a", "kind": "postgres", "configuration": { "connection_info": {
                    "database_url": { "from_env": "DONAT_DATABASE_URL" }, "pool_settings": { "max_connections": 8 } } }, "tables": [] },
                { "name": "b", "kind": "postgres", "configuration": { "connection_info": {
                    "database_url": { "from_env": "DONAT_DATABASE_URL" }, "pool_settings": { "max_connections": 8 } } }, "tables": [] }
            ]
        }))
        .expect("metadata parses");
        let found = problems(&two, 12, 30, 12, None);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("2 Postgres sources open 16 connections"),
            "{found:?}"
        );
    }

    #[test]
    fn a_source_reached_through_the_declarations_own_variable_is_not_counted_against_the_role() {
        // A company's own database, connected as a second source: its address
        // is an `APP_` secret the organization set, on another server, under
        // the company's role. It spends none of the connections the host
        // gave the organization's role, so only its own size is bounded.
        let two: Metadata = serde_json::from_value(json!({
            "version": 3,
            "sources": [
                { "name": "default", "kind": "postgres", "configuration": { "connection_info": {
                    "database_url": { "from_env": "DONAT_GRAPHQL_DATABASE_URL" }, "pool_settings": { "max_connections": 12 } } }, "tables": [] },
                { "name": "shop", "kind": "postgres", "configuration": { "connection_info": {
                    "database_url": { "from_env": "APP_SHOP_DATABASE_URL" }, "pool_settings": { "max_connections": 12 } } }, "tables": [] }
            ]
        }))
        .expect("metadata parses");
        assert!(problems(&two, 12, 30, 12, Some("APP_")).is_empty());
        // Without a prefix, the same two are counted together, as before.
        assert_eq!(problems(&two, 12, 30, 12, None).len(), 1);
        // Its own size is still bounded, and so is its timeout.
        let greedy: Metadata = serde_json::from_value(json!({
            "version": 3,
            "sources": [
                { "name": "shop", "kind": "postgres", "configuration": { "connection_info": {
                    "database_url": { "from_env": "APP_SHOP_DATABASE_URL" },
                    "pool_settings": { "max_connections": 500, "statement_timeout": 0 } } }, "tables": [] }
            ]
        }))
        .expect("metadata parses");
        assert_eq!(problems(&greedy, 12, 30, 12, Some("APP_")).len(), 2);
        // The deployment's own source is counted whatever its variable is
        // called: a declaration cannot move it out of the role's pool.
        let renamed: Metadata = serde_json::from_value(json!({
            "version": 3,
            "sources": [
                { "name": "default", "kind": "postgres", "configuration": { "connection_info": {
                    "database_url": { "from_env": "APP_OWN_URL" }, "pool_settings": { "max_connections": 12 } } }, "tables": [] },
                { "name": "shop", "kind": "postgres", "configuration": { "connection_info": {
                    "database_url": { "from_env": "DONAT_GRAPHQL_DATABASE_URL" }, "pool_settings": { "max_connections": 12 } } }, "tables": [] }
            ]
        }))
        .expect("metadata parses");
        assert_eq!(problems(&renamed, 12, 30, 12, Some("APP_")).len(), 1);
    }
}
