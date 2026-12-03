//! Signed inbound connector webhooks.
//!
//! This is deliberately a narrow provider ingress boundary, not a generic
//! webhook API. It selects only a deployment-declared compiled connector,
//! retains exact raw bytes through signature verification, then passes only a
//! bounded normalized event to the source-local durable Process transaction.
//! A success response is impossible until the delivery audit, provider-event
//! dedupe identity, and optional Process event have committed together.

use std::collections::BTreeMap;

use axum::{
    Router,
    body::to_bytes,
    extract::{Path, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use donat_connector_catalog::TriggerSpec;
use donat_ir::TypedValue;
use sha2::{Digest, Sha256};

use crate::{
    connectors::{VerifiedDelivery, WebhookRejection},
    processes::{
        InvalidSignatureStatus, persist_invalid_from_engine, persist_verified_from_engine,
    },
    state::SharedState,
};

/// The sole provider-facing inbound route. It is intentionally separate from
/// GraphQL, REST, and MCP rather than being a generic caller-configured hook.
pub const CONNECTOR_WEBHOOK_ROUTE: &str = "/v1/connectors/{instance}/webhooks";

/// Build the signed connector-ingress subrouter before the serving binary
/// supplies its immutable application state.
pub fn router() -> Router<SharedState> {
    Router::new().route(CONNECTOR_WEBHOOK_ROUTE, post(receive))
}

/// Receive a signed provider webhook for one compiled connector instance.
///
/// The instance is resolved before the body is read.  This makes undeclared
/// names indistinguishable from other absent routes even if their request body
/// is oversized or malformed. Only the Stripe module currently declares an
/// inbound verifier; HTTP connector instances have no inbound route.
pub async fn receive(
    State(state): State<SharedState>,
    Path(instance): Path<String>,
    request: Request,
) -> Response {
    // The instance as compiled now, so a rotated signing secret verifies the
    // next delivery (ADR operations/014).
    let Some(live) = state.connectors.live_instance(&instance) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(connector) = live.webhook() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let source_name = connector.source_name().to_owned();
    // A trigger this deployment can correlate publishes a catalog snapshot; one
    // that only verifies publishes none, and answers `503` below rather than
    // borrowing the correlated path's machinery.
    let trigger_id = match connector.trigger() {
        None => None,
        Some(TriggerSpec::Webhook { trigger, .. }) => Some(*trigger),
        Some(TriggerSpec::Poll { .. }) => {
            return StatusCode::NOT_FOUND.into_response();
        }
    };
    let raw_body_max_bytes = connector.raw_body_max_bytes();

    let headers = request.headers().clone();
    let raw_body = match to_bytes(request.into_body(), raw_body_max_bytes).await {
        Ok(body) => body,
        Err(_) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
    };
    // The borrowed registry instance ends here: every durable step below works
    // from the immutable Engine snapshot and the owned verified event.
    let verification = connector.verify(&headers, &raw_body);

    match verification {
        // A verified delivery of a connector whose Process-owned inbound
        // transaction has not landed yet (spec 013 §0). It is authentic, and
        // there is nowhere to put it: nothing is parsed beyond what the
        // signature needed, nothing is stored, and the answer is the one the
        // route matrix names.
        //
        // The one exception is a person binding a chat: a `/start <code>`
        // to the bot of a notification channel (spec 023).
        Ok(VerifiedDelivery::Unacknowledged) => {
            match crate::notifications::receive_binding(&state, &instance, &raw_body).await {
                Some(response) => response,
                None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }
        Ok(VerifiedDelivery::Correlated(event)) => {
            let event = *event;
            let Some(trigger) = trigger_id.and_then(|trigger_id| {
                state
                    .connectors
                    .trigger_spec_handle(&source_name, &instance, trigger_id)
            }) else {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            };
            let engine = state.engine_snapshot().await;
            match persist_verified_from_engine(
                engine.as_ref(),
                state.connectors.as_ref(),
                &source_name,
                &instance,
                trigger.as_ref(),
                event,
            )
            .await
            {
                Ok(_) => StatusCode::NO_CONTENT.into_response(),
                Err(error) => {
                    tracing::error!(
                        source = %source_name,
                        connector = %instance,
                        error = %error,
                        "verified connector webhook could not be committed"
                    );
                    StatusCode::SERVICE_UNAVAILABLE.into_response()
                }
            }
        }
        Err(WebhookRejection::PayloadTooLarge) => StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        // A rejection of a connector with no inbound transaction is the same
        // `400` a correlated one earns, and it writes no audit row: this batch
        // delivers verification and rejection, and the audit belongs to the
        // transaction that does not exist yet.
        Err(_) if trigger_id.is_none() => StatusCode::BAD_REQUEST.into_response(),
        Err(rejection) => {
            let status = match rejection {
                WebhookRejection::MissingSignature => InvalidSignatureStatus::Missing,
                WebhookRejection::InvalidSignature => InvalidSignatureStatus::Invalid,
                WebhookRejection::TimestampOutOfTolerance => InvalidSignatureStatus::Expired,
                WebhookRejection::MalformedPayload => InvalidSignatureStatus::Malformed,
                WebhookRejection::UnsupportedEvent => InvalidSignatureStatus::Unsupported,
                WebhookRejection::PayloadTooLarge => {
                    unreachable!("payload-too-large rejection returned above")
                }
            };
            let payload_digest: [u8; 32] = Sha256::digest(&raw_body).into();
            let redacted_metadata = BTreeMap::from([(
                "reason".to_owned(),
                TypedValue::String(rejection.code().to_owned()),
            )]);
            let engine = state.engine_snapshot().await;
            if let Err(error) = persist_invalid_from_engine(
                engine.as_ref(),
                state.connectors.as_ref(),
                &source_name,
                &instance,
                status,
                &payload_digest,
                &redacted_metadata,
            )
            .await
            {
                tracing::warn!(
                    source = %source_name,
                    connector = %instance,
                    error = %error,
                    "invalid connector webhook audit could not be committed"
                );
            }
            StatusCode::BAD_REQUEST.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{body::Body, http::HeaderMap, http::HeaderValue, http::Request};
    use hmac::{Hmac, Mac};
    use tower::ServiceExt;

    use crate::state::{AppState, Engine, SharedState};

    // Named for this test alone: the secret store is the process's.
    const API_KEY_ENV: &str = "ROTATION_WEBHOOK_TEST_API_KEY";
    const WEBHOOK_SECRET_ENV: &str = "ROTATION_WEBHOOK_TEST_SECRET";
    const FIRST: &str = "whsec_rotation_first";
    const SECOND: &str = "whsec_rotation_second";

    fn state() -> SharedState {
        // SAFETY: variables no other test reads.
        unsafe {
            std::env::set_var(API_KEY_ENV, "sk_test_rotation_key");
            std::env::set_var(WEBHOOK_SECRET_ENV, FIRST);
        }
        let metadata: donat_metadata::Metadata = serde_json::from_value(serde_json::json!({
            "version": 3,
            "sources": [{ "name": "default", "kind": "postgres", "configuration": {} }],
            "connectors": [{
                "name": "payments",
                "module": "stripe",
                "config": {
                    "endpoint_identity": "stripe_rotation_test",
                    "credential_identity": "stripe_rotation_credential",
                    "secret_key": { "value_from_env": API_KEY_ENV },
                    "webhook_secret": { "value_from_env": WEBHOOK_SECRET_ENV },
                    "api_version": "2026-07-27"
                },
                "operations": [{
                    "name": "checkout.create_session",
                    "capacity": {
                        "max_in_flight": 1,
                        "rate_limit": { "permits": 1, "per": "1s", "burst": 1 }
                    }
                }]
            }]
        }))
        .expect("metadata deserializes");
        let connectors = Arc::new(
            crate::connectors::ConnectorRegistry::build(&metadata).expect("the instance compiles"),
        );
        Arc::new(AppState {
            rate_limiter: Default::default(),
            call_journal: Default::default(),
            configuration: Default::default(),
            engine: tokio::sync::RwLock::new(Arc::new(
                Engine::bootstrap_checked(metadata).expect("the engine compiles"),
            )),
            connectors,
            default_url: "postgres://unused".to_owned(),
            unauthorized_role: None,
            auth: None,
            stringify_numerics: false,
            infer_function_permissions: true,
            jwt: None,
            auth_hook: None,
            http: reqwest::Client::new(),
            allowlist_enabled: false,
            subscription_permits: Arc::new(tokio::sync::Semaphore::new(1_000)),
            subscription_poll_permits: Arc::new(tokio::sync::Semaphore::new(16)),
            storage: Arc::new(donat_storage::StorageRegistry::default()),
            external_base_url: String::new(),
        })
    }

    fn signed(secret: &str, body: &[u8]) -> HeaderMap {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(format!("{timestamp}.").as_bytes());
        mac.update(body);
        let signature = mac.finalize().into_bytes();
        let mut headers = HeaderMap::new();
        headers.insert(
            "stripe-signature",
            HeaderValue::from_str(&format!("t={timestamp},v1={signature:x}")).unwrap(),
        );
        headers
    }

    async fn deliver(state: SharedState, headers: HeaderMap, body: &[u8]) -> u16 {
        let mut request = Request::builder()
            .method("POST")
            .uri("/v1/connectors/payments/webhooks")
            .body(Body::from(body.to_vec()))
            .unwrap();
        *request.headers_mut() = headers;
        super::router()
            .with_state(state)
            .oneshot(request)
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    /// ADR operations/014: once the signing secret is rotated, the next
    /// delivery is verified with the new one and refused with the old. A
    /// verified delivery here is `503`: no Process takes it in yet.
    #[tokio::test]
    async fn a_rotated_signing_secret_verifies_the_next_delivery() {
        let state = state();
        let body = br#"{"id":"evt_rotation","type":"checkout.session.completed","data":{"object":{"object":"checkout.session","id":"cs_rotation","client_reference_id":"00000000-0000-4000-8000-000000000042","payment_status":"paid"}}}"#;
        assert_eq!(deliver(state.clone(), signed(FIRST, body), body).await, 503);
        assert!(crate::secrets::refresh::store().record(
            WEBHOOK_SECRET_ENV,
            SECOND.into(),
            Some(FIRST)
        ));
        assert_eq!(
            deliver(state.clone(), signed(SECOND, body), body).await,
            503
        );
        assert_eq!(deliver(state, signed(FIRST, body), body).await, 400);
    }
}
