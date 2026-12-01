//! Secrets the editors keep (spec 022 phase 6): the value of a variable a
//! declaration reads (`value_from_env: APP_STRIPE_KEY`), written through the
//! configuration tools and sealed under `DONAT_CREDENTIAL_KEY`. Nothing
//! returns a value: the tools list names and when each was written. Every
//! process serving from the database opens them and holds them where every
//! credential read at the moment of use looks first (`secrets::current`), so
//! a declaration reads a kept secret exactly as it reads the environment.
//!
//! What the environment sets stays the environment's: a variable it sets is
//! not kept here. Credentials read once at start-up (a database URL, an
//! OAuth2 client identity) take a restart, as with any rotated secret.

use crate::credentials::{CredentialIdentity, SealingKey};

use super::db::connect;

/// The largest value kept.
pub const MAX_VALUE_BYTES: usize = 8 * 1024;

/// The row a sealed value belongs to: its variable. A value moved to another
/// row does not open.
fn identity(variable: &str) -> CredentialIdentity {
    CredentialIdentity {
        source: "donat_config".into(),
        connector: "secret".into(),
        instance: variable.into(),
        subject: String::new(),
        token_origin: String::new(),
        holder_tenant: String::new(),
        holder: String::new(),
    }
}

/// Why `variable` cannot be kept, if it cannot: its spelling, the engine's
/// own names, the prefix the deployment allows declarations
/// (`DONAT_METADATA_ENV_PREFIX`), a variable the environment already sets.
pub fn variable_refusal(
    variable: &str,
    prefix: Option<&str>,
    in_environment: bool,
) -> Option<String> {
    let mut chars = variable.chars();
    let spelled = chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && variable.len() <= 128;
    if !spelled {
        return Some(format!(
            "`{variable}` is not a variable name: upper-case letters, digits and `_`, starting with a letter"
        ));
    }
    if variable.starts_with("DONAT_") {
        return Some(format!(
            "`{variable}` is one of the engine's own settings, which the deployment sets; a kept secret is the application's"
        ));
    }
    if let Some(prefix) = prefix.filter(|prefix| !prefix.is_empty())
        && !variable.starts_with(prefix)
    {
        return Some(format!(
            "`{variable}` is outside `{prefix}`, the prefix this deployment lets declarations read"
        ));
    }
    if in_environment {
        return Some(format!(
            "the deployment's environment sets `{variable}` itself; it is changed where the deployment is configured"
        ));
    }
    None
}

/// Keep `value` as `variable`'s, sealed; journalled under `actor` without it.
pub async fn put(
    database_url: &str,
    key: &SealingKey,
    variable: &str,
    value: &str,
    actor: &str,
) -> anyhow::Result<()> {
    let sealed = key.seal(&identity(variable), value.as_bytes());
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    transaction
        .execute(
            "INSERT INTO donat_config.secret (variable, sealed, updated_by) VALUES ($1, $2, $3)
             ON CONFLICT (variable) DO UPDATE
               SET sealed = EXCLUDED.sealed, updated_by = EXCLUDED.updated_by, updated_at = now()",
            &[&variable, &sealed, &actor],
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO donat_config.journal (actor, action, path) VALUES ($1, 'secret_written', $2)",
            &[&actor, &variable],
        )
        .await?;
    transaction.commit().await?;
    Ok(())
}

/// Stop keeping `variable`; `false` when it was not kept.
pub async fn delete(database_url: &str, variable: &str, actor: &str) -> anyhow::Result<bool> {
    let mut client = connect(database_url).await?;
    let transaction = client.transaction().await?;
    let deleted = transaction
        .execute(
            "DELETE FROM donat_config.secret WHERE variable = $1",
            &[&variable],
        )
        .await?
        > 0;
    if deleted {
        transaction
            .execute(
                "INSERT INTO donat_config.journal (actor, action, path) VALUES ($1, 'secret_deleted', $2)",
                &[&actor, &variable],
            )
            .await?;
    }
    transaction.commit().await?;
    Ok(deleted)
}

/// One kept secret, as the tools list it: never its value.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Kept {
    pub variable: String,
    pub updated_by: String,
    pub updated_at: String,
}

/// The kept secrets, by variable.
pub async fn list(database_url: &str) -> anyhow::Result<Vec<Kept>> {
    let client = connect(database_url).await?;
    Ok(client
        .query(
            "SELECT variable, updated_by,
                    to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')
               FROM donat_config.secret ORDER BY variable",
            &[],
        )
        .await?
        .iter()
        .map(|row| Kept {
            variable: row.get(0),
            updated_by: row.get(1),
            updated_at: row.get(2),
        })
        .collect())
}

/// Every kept secret, opened. A value that does not open (sealed under
/// another key, or moved between rows) is left out and named.
pub async fn open_all(
    database_url: &str,
    key: &SealingKey,
) -> anyhow::Result<(Vec<(String, String)>, Vec<String>)> {
    let client = connect(database_url).await?;
    let mut opened = Vec::new();
    let mut unopened = Vec::new();
    for row in client
        .query(
            "SELECT variable, sealed FROM donat_config.secret ORDER BY variable",
            &[],
        )
        .await?
    {
        let variable: String = row.get(0);
        let sealed: Vec<u8> = row.get(1);
        match key
            .open(&identity(&variable), &sealed)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes.expose().to_vec()).ok())
        {
            Some(value) => opened.push((variable, value)),
            None => unopened.push(variable),
        }
    }
    Ok((opened, unopened))
}

/// The variables this process holds a kept secret for: whatever wrote them —
/// the look every serving process takes, or a tool answered here — so a
/// secret let go anywhere is let go here on the next look.
fn held() -> std::sync::MutexGuard<'static, std::collections::BTreeSet<String>> {
    static HELD: std::sync::OnceLock<std::sync::Mutex<std::collections::BTreeSet<String>>> =
        std::sync::OnceLock::new();
    HELD.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Hold one kept secret now. A variable the environment sets is the
/// environment's, on every process: it is not held, whatever was kept.
pub fn hold_one(variable: &str, value: String) -> bool {
    if std::env::var_os(variable).is_some() {
        return false;
    }
    let store = crate::secrets::refresh::store();
    let before = store.get(variable);
    store.record(variable, value, before.as_deref());
    held().insert(variable.to_string());
    true
}

/// Let one kept secret go now: reads fall back to the environment.
pub fn let_go(variable: &str) {
    if held().remove(variable) {
        crate::secrets::refresh::store().forget(variable);
    }
}

/// Hold exactly the kept secrets `opened`: every one the environment does not
/// set, and none other this process held. The variables kept but set by the
/// environment are returned, to be said.
pub fn hold(opened: Vec<(String, String)>) -> Vec<String> {
    let now: std::collections::BTreeSet<String> = opened
        .iter()
        .map(|(variable, _)| variable.clone())
        .collect();
    let gone: Vec<String> = held()
        .iter()
        .filter(|v| !now.contains(*v))
        .cloned()
        .collect();
    for variable in gone {
        let_go(&variable);
    }
    let mut shadowed = Vec::new();
    for (variable, value) in opened {
        if !hold_one(&variable, value) {
            let_go(&variable);
            shadowed.push(variable);
        }
    }
    shadowed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_application_variable_the_environment_leaves_unset_is_kept() {
        assert_eq!(
            variable_refusal("APP_STRIPE_KEY", Some("APP_"), false),
            None
        );
        assert!(
            variable_refusal("app_key", None, false)
                .unwrap()
                .contains("not a variable name")
        );
        assert!(
            variable_refusal("DONAT_AUTH_SESSION_KEY", None, false)
                .unwrap()
                .contains("engine's own")
        );
        assert!(
            variable_refusal("STRIPE_KEY", Some("APP_"), false)
                .unwrap()
                .contains("outside `APP_`")
        );
        assert!(
            variable_refusal("APP_KEY", None, true)
                .unwrap()
                .contains("environment sets")
        );
    }

    #[test]
    fn a_kept_secret_is_read_as_the_variable_and_let_go_when_no_longer_kept() {
        let variable = "APP_TEST_KEPT_SECRET_HOLD";
        hold(vec![(variable.to_string(), "one".to_string())]);
        assert_eq!(crate::secrets::current(variable).as_deref(), Some("one"));
        hold(vec![(variable.to_string(), "two".to_string())]);
        assert_eq!(crate::secrets::current(variable).as_deref(), Some("two"));
        // Kept by a tool on this process, then gone from the store: let go.
        assert!(hold_one("APP_TEST_KEPT_SECRET_TOOL", "x".into()));
        hold(Vec::new());
        assert_eq!(crate::secrets::current(variable), None);
        assert_eq!(crate::secrets::current("APP_TEST_KEPT_SECRET_TOOL"), None);
        // What the environment sets stays the environment's.
        let path = std::env::var("PATH").unwrap();
        assert_eq!(
            hold(vec![("PATH".to_string(), "kept".to_string())]),
            ["PATH"]
        );
        assert_eq!(crate::secrets::current("PATH"), Some(path));
    }

    #[test]
    fn a_sealed_value_opens_only_as_its_own_variable() {
        let key = SealingKey::from_base64(&SealingKey::generate_base64_for_tests()).unwrap();
        let sealed = key.seal(&identity("APP_A"), b"one");
        assert_eq!(
            key.open(&identity("APP_A"), &sealed).unwrap().expose(),
            b"one"
        );
        assert!(key.open(&identity("APP_B"), &sealed).is_err());
    }
}
