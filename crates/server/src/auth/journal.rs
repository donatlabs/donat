//! `donat.auth_event`: what happened to whose account, as the engine saw it.
//!
//! The login writes one row for each thing an operator may later need to
//! account for — a sign-in and a refused one, a password changed, every
//! session ended, an application connected or ended, a key issued or revoked
//! — and none for the ordinary life of a session: not a request, not a
//! refresh of a token an application already holds.
//!
//! Best-effort, and off the request's path: [`record`] hands the row to a
//! task of its own and returns, so a journal that cannot be written delays no
//! answer and fails none — it is said in the log at `warn`. A deployment reads
//! the table through its own permissions, like any other.
//!
//! Nothing secret is ever recorded: no password, no token, no code, no key, no
//! link. The `detail` of every kind is a fixed shape built here, never a value
//! a request chose beyond the address it typed.

use serde_json::{Value as Json, json};

use super::LOG;
use crate::state::SharedState;

/// What happened. The names are the table's own check constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Signed in with a password.
    SignIn,
    /// Signed in through a single sign-on provider.
    SignInSso,
    /// A password sign-in refused: the credentials, a blocked row, no role,
    /// or too many attempts.
    SignInFailed,
    /// Every session of the account ended, by the person.
    SignOutEverywhere,
    /// The person changed their password.
    PasswordChanged,
    /// A sign-in with a password that must be changed first.
    PasswordChangeRequired,
    /// A recovery link was recorded for the account.
    RecoveryRequested,
    /// An invitation or a recovery link was accepted.
    InvitationAccepted,
    /// An application was handed its first session under a new connection.
    ApplicationConnected,
    /// The person ended one of their connections.
    ApplicationEnded,
    /// An application ended its own connection.
    ApplicationRevoked,
    /// The person approved a device's code.
    DeviceApproved,
    /// The person refused a device's code.
    DeviceDenied,
    /// The person issued an access key.
    KeyIssued,
    /// The person replaced a key with a new one.
    KeyRotated,
    /// The person revoked a key.
    KeyRevoked,
    /// The person started connecting their own account at an upstream.
    UpstreamConnectStarted,
    /// The person's account at an upstream was connected.
    UpstreamConnected,
    /// A step of connecting an upstream account was refused, and why.
    UpstreamConnectRefused,
    /// The person disconnected their own account at an upstream.
    UpstreamDisconnected,
}

impl Kind {
    pub const ALL: [Kind; 20] = [
        Kind::SignIn,
        Kind::SignInSso,
        Kind::SignInFailed,
        Kind::SignOutEverywhere,
        Kind::PasswordChanged,
        Kind::PasswordChangeRequired,
        Kind::RecoveryRequested,
        Kind::InvitationAccepted,
        Kind::ApplicationConnected,
        Kind::ApplicationEnded,
        Kind::ApplicationRevoked,
        Kind::DeviceApproved,
        Kind::DeviceDenied,
        Kind::KeyIssued,
        Kind::KeyRotated,
        Kind::KeyRevoked,
        Kind::UpstreamConnectStarted,
        Kind::UpstreamConnected,
        Kind::UpstreamConnectRefused,
        Kind::UpstreamDisconnected,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::SignIn => "sign_in",
            Kind::SignInSso => "sign_in_sso",
            Kind::SignInFailed => "sign_in_failed",
            Kind::SignOutEverywhere => "sign_out_everywhere",
            Kind::PasswordChanged => "password_changed",
            Kind::PasswordChangeRequired => "password_change_required",
            Kind::RecoveryRequested => "recovery_requested",
            Kind::InvitationAccepted => "invitation_accepted",
            Kind::ApplicationConnected => "application_connected",
            Kind::ApplicationEnded => "application_ended",
            Kind::ApplicationRevoked => "application_revoked",
            Kind::DeviceApproved => "device_approved",
            Kind::DeviceDenied => "device_denied",
            Kind::KeyIssued => "key_issued",
            Kind::KeyRotated => "key_rotated",
            Kind::KeyRevoked => "key_revoked",
            Kind::UpstreamConnectStarted => "upstream_connect_started",
            Kind::UpstreamConnected => "upstream_connected",
            Kind::UpstreamConnectRefused => "upstream_connect_refused",
            Kind::UpstreamDisconnected => "upstream_disconnected",
        }
    }
}

/// Why a password sign-in was refused, as its event says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No such account, no password on it, or the wrong password — told
    /// apart nowhere, the journal included.
    Credentials,
    Blocked,
    NoRole,
    Throttled,
}

impl Refusal {
    fn as_str(self) -> &'static str {
        match self {
            Refusal::Credentials => "credentials",
            Refusal::Blocked => "blocked",
            Refusal::NoRole => "no_role",
            Refusal::Throttled => "throttled",
        }
    }
}

/// One row of the journal, before it is written.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub kind: Kind,
    pub user_id: Option<String>,
    pub email: Option<String>,
    pub client_id: Option<String>,
    pub key_id: Option<String>,
    pub address: Option<String>,
    pub detail: Json,
}

impl Event {
    pub fn new(kind: Kind) -> Self {
        Event {
            kind,
            user_id: None,
            email: None,
            client_id: None,
            key_id: None,
            address: None,
            detail: json!({}),
        }
    }

    /// A password sign-in refused for `reason`, with the address that was
    /// typed — never the password.
    ///
    /// What was typed is recorded only if it has the shape of an address.
    /// People type their password into the address field, and the journal
    /// must not become the place it can be read; anything else is recorded as
    /// "not an address", and nothing of it is kept.
    pub fn sign_in_failed(email: &str, reason: Refusal) -> Self {
        let mut event = Event::new(Kind::SignInFailed);
        match super::claims::email_address(email) {
            Some(address) => {
                event.email = Some(address);
                event.detail = json!({ "reason": reason.as_str() });
            }
            None => {
                event.detail = json!({ "reason": reason.as_str(), "typed": "not an address" });
            }
        }
        event
    }

    pub fn user(mut self, user_id: &str) -> Self {
        self.user_id = Some(user_id.to_string());
        self
    }

    pub fn client(mut self, client_id: &str) -> Self {
        self.client_id = Some(client_id.to_string());
        self
    }

    pub fn key(mut self, key_id: &str) -> Self {
        self.key_id = Some(key_id.to_string());
        self
    }

    pub fn address(mut self, address: String) -> Self {
        self.address = Some(address);
        self
    }

    pub fn detail(mut self, detail: Json) -> Self {
        self.detail = detail;
        self
    }
}

/// Write `event` through `client`, now.
///
/// For a caller already off the request's path — the recovery link is
/// recorded after its answer was sent — and for [`record`].
pub async fn write(
    client: &deadpool_postgres::Client,
    event: &Event,
) -> Result<(), tokio_postgres::Error> {
    client
        .execute(
            "insert into donat.auth_event \
               (kind, user_id, email, client_id, key_id, address, detail) \
             values ($1, $2, $3, $4::text::uuid, $5::text::uuid, $6, $7::text::jsonb)",
            &[
                &event.kind.as_str(),
                &event.user_id,
                &event.email,
                &event.client_id,
                &event.key_id,
                &event.address,
                &event.detail.to_string(),
            ],
        )
        .await?;
    Ok(())
}

/// Write `event` the way a journal that must not get in the way is written:
/// in a task of its own, a failure said at `warn` and nothing more.
pub fn record(state: &SharedState, event: Event) {
    let state = state.clone();
    tokio::spawn(async move {
        let Some(client) = super::database(&state).await else {
            tracing::warn!(
                target: LOG,
                "a `{}` event could not be journaled: no database",
                event.kind.as_str()
            );
            return;
        };
        if let Err(error) = write(&client, &event).await {
            tracing::warn!(
                target: LOG,
                "a `{}` event could not be journaled: {error}",
                event.kind.as_str()
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The migration that last wrote the kind check constraint.
    const MIGRATION: &str =
        include_str!("../../../../migrations/V20261130160000__donat_upstream_connect.sql");

    #[test]
    fn every_kind_is_one_the_table_accepts_and_the_table_accepts_no_other() {
        let mut named = std::collections::BTreeSet::new();
        for kind in Kind::ALL {
            assert!(
                MIGRATION.contains(&format!("'{}'", kind.as_str())),
                "{} is missing from the check constraint",
                kind.as_str()
            );
            assert!(named.insert(kind.as_str()), "{} twice", kind.as_str());
        }
        let constraint = MIGRATION
            .split_once("check (kind in (")
            .and_then(|(_, rest)| rest.split_once("))"))
            .map(|(list, _)| list)
            .expect("the kind check constraint");
        let listed = constraint.matches('\'').count() / 2;
        assert_eq!(
            listed,
            Kind::ALL.len(),
            "the constraint names exactly the kinds"
        );
    }

    #[test]
    fn a_refused_sign_in_records_the_address_typed_and_why_and_nothing_else() {
        let event = Event::sign_in_failed("ada@example.test", Refusal::Throttled)
            .address("192.0.2.1".to_string());
        assert_eq!(event.kind, Kind::SignInFailed);
        assert_eq!(event.email.as_deref(), Some("ada@example.test"));
        assert_eq!(event.detail, json!({ "reason": "throttled" }));
        assert_eq!(event.user_id, None);
        for (reason, said) in [
            (Refusal::Credentials, "credentials"),
            (Refusal::Blocked, "blocked"),
            (Refusal::NoRole, "no_role"),
        ] {
            assert_eq!(
                Event::sign_in_failed("x@example.test", reason).detail,
                json!({ "reason": said })
            );
        }
    }

    /// A password typed into the address field is not an address, and is not
    /// written down: the event says something that was not an address was
    /// typed, and keeps nothing of it.
    #[test]
    fn what_was_typed_is_kept_only_when_it_is_shaped_like_an_address() {
        for typed in [
            "correct horse battery staple",
            "hunter2",
            "ada@",
            "@example.test",
            "",
        ] {
            let event = Event::sign_in_failed(typed, Refusal::Credentials);
            assert_eq!(event.email, None, "{typed:?}");
            assert_eq!(
                event.detail,
                json!({ "reason": "credentials", "typed": "not an address" }),
                "{typed:?}"
            );
            assert!(
                typed.is_empty() || !format!("{event:?}").contains(typed),
                "nothing of {typed:?} is kept"
            );
        }
        let event = Event::sign_in_failed("ada@example.test", Refusal::Throttled);
        assert_eq!(event.email.as_deref(), Some("ada@example.test"));
    }
}
