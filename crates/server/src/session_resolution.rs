//! How this deployment resolves a session, read once for `serve` and for
//! `validate`.
//!
//! A role is established by a verified token or an authentication hook, and
//! the engine's own login issues one more kind of verified token. Which of
//! these a deployment has is configuration, and a configuration the engine
//! cannot honour stops `serve` before it opens a listener. `validate` is the
//! deploy gate in front of `serve`, so it has to refuse the same things — or a
//! deployment passes the gate, its new replicas never become ready, and the
//! old ones go on serving the previous release without anybody being told why.
//!
//! The two commands therefore call the same function here. Neither keeps a
//! copy of these checks, so the gate cannot drift from what it guards.

use donat_metadata::Metadata;

use crate::auth::{Auth, AuthConfig};
use crate::jwt::JwtConfig;

/// The ways a request can come to carry a session, as the environment
/// configures them. Building one is the check: a configuration that cannot be
/// honoured is an error, never a mechanism quietly left out.
pub struct SessionResolution {
    /// The engine's own login, when `DONAT_AUTH_SESSION_KEY` is set.
    pub auth: Option<Auth>,
    /// An outside issuer's tokens (`DONAT_GRAPHQL_JWT_SECRET`).
    pub jwt: Option<JwtConfig>,
    /// `DONAT_GRAPHQL_AUTH_HOOK` and its mode.
    pub auth_hook: Option<(String, String)>,
    /// `DONAT_GRAPHQL_UNAUTHORIZED_ROLE`.
    pub unauthorized_role: Option<String>,
}

impl SessionResolution {
    /// Read from the process environment.
    pub fn from_env() -> anyhow::Result<Self> {
        Self::from_lookup(
            |name| std::env::var(name).ok(),
            std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()),
        )
    }

    /// Read through `lookup`; `names` is every variable the environment sets,
    /// which is how a retired one is found.
    ///
    /// The order is the order `serve` has always refused in, so an operator
    /// sees the same first complaint from either command.
    pub fn from_lookup(
        lookup: impl Fn(&str) -> Option<String>,
        names: impl IntoIterator<Item = String>,
    ) -> anyhow::Result<Self> {
        // A deployment still configured for the login this engine no longer
        // has is told so, rather than started without one.
        let retired = crate::auth::config::retired_variables(names);
        if !retired.is_empty() {
            anyhow::bail!(
                "{}",
                crate::auth::config::retired_variables_message(&retired)
            );
        }
        // The engine's own login. Like every other part of authentication, a
        // configuration the engine cannot honor stops the boot rather than
        // quietly leaving the deployment without a way in.
        let auth = AuthConfig::from_lookup(&lookup)
            .map_err(|e| anyhow::anyhow!("the login configuration is unusable: {e}"))?
            .map(Auth::new)
            .transpose()
            .map_err(|e| anyhow::anyhow!("the session signing key is unusable: {e}"))?;
        // A JWT configuration the engine cannot parse stops the boot. Dropping
        // it would disable token verification without saying so, and every
        // request would silently become the unauthorized role.
        let jwt_secret = lookup("DONAT_GRAPHQL_JWT_SECRET");
        let jwt = jwt_secret
            .as_deref()
            .filter(|raw| !raw.trim().is_empty())
            .map(JwtConfig::from_env_value)
            .transpose()
            .map_err(|e| anyhow::anyhow!("DONAT_GRAPHQL_JWT_SECRET is unusable: {e}"))?;
        // One key, one issuer. Configured as an outside issuer's key too, the
        // session key would let a session be verified on that path — where
        // nothing checks it against its row, so a blocked user's session would
        // go on being answered.
        if let Some(auth) = &auth
            && jwt_secret.is_some_and(|raw| auth.config.shares_key_with(&raw))
        {
            anyhow::bail!(
                "DONAT_GRAPHQL_JWT_SECRET verifies with the same key DONAT_AUTH_SESSION_KEY signs \
                 with. They are two issuers and need two keys: generate another for one of them."
            );
        }
        let auth_hook = lookup("DONAT_GRAPHQL_AUTH_HOOK").map(|url| {
            let mode = lookup("DONAT_GRAPHQL_AUTH_HOOK_MODE").unwrap_or_else(|| "GET".to_string());
            (url, mode)
        });
        let unauthorized_role = lookup("DONAT_GRAPHQL_UNAUTHORIZED_ROLE");
        require_a_way_to_answer(
            jwt.is_some() || auth.is_some(),
            auth_hook.is_some(),
            unauthorized_role.is_some(),
        )?;
        Ok(Self {
            auth,
            jwt,
            auth_hook,
            unauthorized_role,
        })
    }

    /// What `metadata` asks of a session that this configuration cannot give.
    ///
    /// Only here are both the declarations and the configuration known, so
    /// these are checked once the metadata is loaded; `serve` refuses to start
    /// on the first one, and `validate` reports it.
    pub fn refusal_for(&self, metadata: &Metadata) -> Option<String> {
        // A tenanted deployment whose tokens cannot carry a tenant refuses
        // every request to every tenanted table, one at a time, for as long as
        // it runs. The one place that is worth learning is here.
        //
        // Checked where it can be: a `claims_map` is an exhaustive list, so a
        // tenant variable missing from it can never arrive. Only where the
        // claims_map is what actually answers — an auth hook returns a session
        // before the JWT configuration is ever consulted, so its map is dead
        // configuration and refusing over it would stop a deployment whose
        // every request does carry a tenant. The engine's own sessions carry
        // the tenant of the user's row under whatever the declaration names,
        // so they need no check of this kind.
        if let Some(tenancy) = &metadata.tenancy
            && self.auth_hook.is_none()
            && self
                .jwt
                .as_ref()
                .and_then(|jwt| jwt.can_carry(&tenancy.variable))
                == Some(false)
        {
            return Some(format!(
                "source `{}` declares tenancy on {}, but nothing in this deployment says where a \
                 token carries it: DONAT_GRAPHQL_JWT_SECRET declares a claims_map and that map \
                 has no entry for this variable, so add one naming the claim the provider puts \
                 the tenant in. Without it every request to a tenanted table is refused for \
                 carrying no tenant.",
                tenancy.source, tenancy.variable,
            ));
        }
        // A stored query is kept for a person. The role every unauthenticated
        // request runs as is nobody in particular, so it may not be one that
        // stores.
        if let Some(problem) =
            crate::mcp::unauthorized_store_role(metadata, self.unauthorized_role.as_deref())
        {
            return Some(problem);
        }
        // A request for approval, and a decision, belong to a person: the role
        // every unauthenticated request runs as may be neither a requester nor
        // an approver of a supervised tool.
        if let Some(problem) =
            crate::mcp::unauthorized_approval_role(metadata, self.unauthorized_role.as_deref())
        {
            return Some(problem);
        }
        // A call to an upstream held per person is made with the caller's own
        // account: the role every unauthenticated request runs as is nobody
        // who could have one.
        if let Some(problem) = crate::mcp::gateway::unauthorized_upstream_role(
            metadata,
            self.unauthorized_role.as_deref(),
        ) {
            return Some(problem);
        }
        // The provider's role creates and removes people: the role every
        // unauthenticated request runs as may not be it.
        if let Some(problem) =
            donat_metadata::scim::unauthorized_problem(metadata, self.unauthorized_role.as_deref())
        {
            return Some(problem);
        }
        // An unanswered question is kept for a person and read by one: the
        // role every unauthenticated request runs as may neither report nor
        // read them.
        if let Some(problem) =
            crate::mcp::unauthorized_unanswered_role(metadata, self.unauthorized_role.as_deref())
        {
            return Some(problem);
        }
        // The journal is read by a person: the role every unauthenticated
        // request runs as may not read it.
        crate::journal::unauthorized_journal_role(metadata, self.unauthorized_role.as_deref())
    }
}

/// Why a deployment can resolve no session at all, if it cannot.
///
/// A deployment with no JWT verification, no authentication hook and no
/// login of its own can still serve a public surface — every request becomes
/// `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` — but one with none of them AND no
/// unauthorized role has no session to run any request under, so every
/// request it will ever receive is already decided. Saying that at boot beats
/// discovering it one denied request at a time.
fn missing_authentication(
    verified_tokens: bool,
    auth_hook: bool,
    unauthorized_role: bool,
) -> Option<&'static str> {
    (!verified_tokens && !auth_hook && !unauthorized_role).then_some(
        "no session can be resolved: set DONAT_GRAPHQL_JWT_SECRET to verify \
         tokens, DONAT_GRAPHQL_AUTH_HOOK to resolve them elsewhere, \
         DONAT_AUTH_SESSION_KEY with DONAT_AUTH_PUBLIC_URL to sign people in \
         with the engine's own login, or DONAT_GRAPHQL_UNAUTHORIZED_ROLE to \
         serve every request as one explicit role. This engine has no admin \
         role and honors no role header on its own, so without one of them \
         every request is denied.",
    )
}

fn require_a_way_to_answer(
    verified_tokens: bool,
    auth_hook: bool,
    unauthorized_role: bool,
) -> anyhow::Result<()> {
    match missing_authentication(verified_tokens, auth_hook, unauthorized_role) {
        Some(message) => Err(anyhow::anyhow!(message)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{SessionResolution, missing_authentication, require_a_way_to_answer};

    const SESSION_KEY: &str = "unit-test-session-signing-key-0123456789abcdef";
    const PUBLIC_URL: &str = "https://app.example.com";

    fn resolve(environment: &[(&str, &str)]) -> anyhow::Result<SessionResolution> {
        let environment: HashMap<String, String> = environment
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let names: Vec<String> = environment.keys().cloned().collect();
        SessionResolution::from_lookup(|name| environment.get(name).cloned(), names)
    }

    fn refusal(environment: &[(&str, &str)]) -> String {
        match resolve(environment) {
            Ok(_) => panic!("{environment:?} was accepted"),
            Err(error) => error.to_string(),
        }
    }

    /// A deployment that can resolve no session at all must not boot, and any
    /// one of the ways to resolve one is enough to let it.
    #[test]
    fn a_deployment_that_can_answer_nobody_refuses_to_boot() {
        let message =
            missing_authentication(false, false, false).expect("nothing can resolve a session");
        assert!(message.contains("DONAT_GRAPHQL_JWT_SECRET"));
        assert!(message.contains("DONAT_GRAPHQL_AUTH_HOOK"));
        assert!(message.contains("DONAT_GRAPHQL_UNAUTHORIZED_ROLE"));
        assert!(message.contains("DONAT_AUTH_SESSION_KEY"));
        assert!(require_a_way_to_answer(false, false, false).is_err());
        for (tokens, auth_hook, unauthorized_role) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (true, true, true),
        ] {
            assert!(
                missing_authentication(tokens, auth_hook, unauthorized_role).is_none(),
                "tokens={tokens} auth_hook={auth_hook} unauthorized_role={unauthorized_role} \
                 must boot"
            );
            assert!(require_a_way_to_answer(tokens, auth_hook, unauthorized_role).is_ok());
        }
    }

    #[test]
    fn an_empty_environment_resolves_nothing_and_says_so() {
        assert!(refusal(&[]).contains("no session can be resolved"));
    }

    /// Each of the four ways in is enough on its own, the engine's own login
    /// included.
    #[test]
    fn any_one_way_in_is_enough() {
        let hs = r#"{"type":"HS256","key":"an-outside-issuers-key-0123456789abcdef"}"#;
        for environment in [
            vec![("DONAT_GRAPHQL_JWT_SECRET", hs)],
            vec![("DONAT_GRAPHQL_AUTH_HOOK", "http://hook.invalid/")],
            vec![("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous")],
            vec![
                ("DONAT_AUTH_SESSION_KEY", SESSION_KEY),
                ("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL),
            ],
        ] {
            assert!(resolve(&environment).is_ok(), "{environment:?} was refused");
        }
    }

    #[test]
    fn a_login_setting_without_a_session_key_is_refused_by_name() {
        let message = refusal(&[
            ("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL),
            ("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous"),
        ]);
        assert!(
            message.contains("DONAT_AUTH_PUBLIC_URL is set but the login is off"),
            "{message}"
        );
        let message = refusal(&[
            ("DONAT_SSO_DEFAULT_ROLE", "viewer"),
            ("DONAT_GRAPHQL_UNAUTHORIZED_ROLE", "anonymous"),
        ]);
        assert!(message.contains("DONAT_SSO_DEFAULT_ROLE"), "{message}");
    }

    #[test]
    fn a_short_session_key_is_refused_without_being_echoed() {
        let message = refusal(&[
            ("DONAT_AUTH_SESSION_KEY", "too-short"),
            ("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL),
        ]);
        assert!(message.contains("DONAT_AUTH_SESSION_KEY"), "{message}");
        assert!(!message.contains("too-short"), "{message}");
    }

    #[test]
    fn an_unusable_jwt_secret_is_refused() {
        let message = refusal(&[("DONAT_GRAPHQL_JWT_SECRET", "not json")]);
        assert!(
            message.contains("DONAT_GRAPHQL_JWT_SECRET is unusable"),
            "{message}"
        );
        // Empty is unset, not unusable.
        let message = refusal(&[("DONAT_GRAPHQL_JWT_SECRET", "  ")]);
        assert!(message.contains("no session can be resolved"), "{message}");
    }

    #[test]
    fn one_key_for_both_issuers_is_refused_without_being_echoed() {
        let outside = format!(r#"{{"type":"HS256","key":"{SESSION_KEY}"}}"#);
        let message = refusal(&[
            ("DONAT_AUTH_SESSION_KEY", SESSION_KEY),
            ("DONAT_AUTH_PUBLIC_URL", PUBLIC_URL),
            ("DONAT_GRAPHQL_JWT_SECRET", &outside),
        ]);
        assert!(
            message.contains("two issuers and need two keys"),
            "{message}"
        );
        assert!(!message.contains(SESSION_KEY), "{message}");
    }

    #[test]
    fn a_retired_login_variable_is_refused_first() {
        let message = refusal(&[
            ("DONAT_OIDC", "{}"),
            ("DONAT_GRAPHQL_JWT_SECRET", "not json"),
        ]);
        assert!(message.contains("DONAT_OIDC is set"), "{message}");
    }

    #[test]
    fn the_hook_mode_defaults_to_get() {
        let resolved = resolve(&[("DONAT_GRAPHQL_AUTH_HOOK", "http://hook.invalid/")])
            .expect("a hook is a way in");
        assert_eq!(
            resolved.auth_hook,
            Some(("http://hook.invalid/".to_string(), "GET".to_string()))
        );
    }
}
