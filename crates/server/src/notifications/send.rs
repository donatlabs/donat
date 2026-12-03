//! The delivery loop: what is owed is sent, and what came of it is written
//! down (spec 023, "How it is delivered").
//!
//! A pass claims the deliveries that are due one at a time, with `for update
//! skip locked`, each just before its own send, and marks it `unknown` with
//! one more attempt in the claim's own statement: a send that is started and
//! never recorded —
//! the engine stopped, the connection dropped — stays `unknown` and is never
//! sent again. A message is at most once (ADR declarative-saas/063): Telegram
//! publishes no idempotency key, and a repeat is a second message. What the
//! provider answered then decides the row: `sent`; `pending` again with a
//! backoff when it refused for now (`429`, `5xx`), up to five attempts;
//! `failed` when it refused for good, with its status and never its body; and
//! `unknown` when no answer came.
//!
//! The loop waits with [`crate::shutdown::idle`], and a pass looks at the
//! shutdown token before every send, so a draining deployment stops it after
//! the send in flight; every delivery it did not reach stays `pending`. Deliveries older than 30 days, and codes a day past
//! their expiry, are removed hourly.

use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;

use super::NotificationStore;
use crate::connectors::{ConnectorErrorClass, ConnectorFailure};
use crate::state::{Engine, SharedState};

/// How many times a refused send is tried before it is `failed`.
pub(crate) const MAX_ATTEMPTS: i32 = 5;
/// How long a delivery is kept, in days.
pub(crate) const KEEP_DAYS: i32 = 30;
/// How many deliveries one pass sends, one after another, before it looks at
/// the clock again.
const BATCH: i64 = 20;
/// How many rows one sweep statement removes.
const SWEEP_BATCH: i64 = 1_000;
/// How often the sweep runs.
const SWEEP_INTERVAL: Duration = Duration::from_secs(3_600);

/// How often the loop looks for what is due, unless the deployment says
/// otherwise in milliseconds.
const POLL: Duration = Duration::from_secs(1);
const POLL_VARIABLE: &str = "DONAT_NOTIFICATION_POLL_MILLISECONDS";
/// How long one send may take before its outcome is unknown.
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const SEND_TIMEOUT_VARIABLE: &str = "DONAT_NOTIFICATION_SEND_TIMEOUT_MILLISECONDS";
/// The first backoff after a refusal; each further one doubles it.
const RETRY: Duration = Duration::from_secs(30);
const RETRY_VARIABLE: &str = "DONAT_NOTIFICATION_RETRY_MILLISECONDS";

/// Claim the one delivery due first, just before it is sent: marked
/// `unknown` with one more attempt in the same statement, so nothing claimed
/// is ever sent twice, and nothing is marked that is not about to be sent.
pub(crate) const CLAIM_STATEMENT: &str = "\
update donat.notification_delivery d
   set status = 'unknown', attempts = d.attempts + 1, updated_at = now()
  from donat.notification_binding b
 where d.id = (select id from donat.notification_delivery
                where status = 'pending' and next_attempt_at <= now()
                order by next_attempt_at, id
                limit 1
                for update skip locked)
   and b.id = d.binding_id
returning d.id, d.channel, d.body, d.link, d.attempts, b.address";

/// The provider took it. `$1` the delivery.
const SENT: &str = "\
update donat.notification_delivery
   set status = 'sent', provider_status = null, updated_at = now()
 where id = $1::uuid and status = 'unknown'";

/// The provider refused for now: tried again after `$2` milliseconds. `$3` its
/// status.
const RETRY_LATER: &str = "\
update donat.notification_delivery
   set status = 'pending', provider_status = $3::int,
       next_attempt_at = now() + $2::bigint * interval '1 millisecond', updated_at = now()
 where id = $1::uuid and status = 'unknown'";

/// The provider refused for good, or the message could not be made. `$2` its
/// status, or null.
const FAILED: &str = "\
update donat.notification_delivery
   set status = 'failed', provider_status = $2::int, updated_at = now()
 where id = $1::uuid and status = 'unknown'";

/// One batch of old deliveries removed: `$1` the most rows, `$2` the days.
pub(crate) const REMOVE_DELIVERIES: &str = "\
delete from donat.notification_delivery
 where id in (select id from donat.notification_delivery
               where created_at <= now() - make_interval(days => $2::int)
               order by created_at
               limit $1::bigint
               for update skip locked)";

/// One batch of codes a day past their expiry removed: `$1` the most rows.
pub(crate) const REMOVE_CODES: &str = "\
delete from donat.notification_code
 where code_hash in (select code_hash from donat.notification_code
                      where expires_at <= now() - interval '1 day'
                      limit $1::bigint
                      for update skip locked)";

/// What one sweep removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SweepCounts {
    pub(crate) deliveries: u64,
    pub(crate) codes: u64,
}

fn millis(variable: &str, default: Duration) -> Duration {
    std::env::var(variable)
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .map(|millis| Duration::from_millis(millis.max(1)))
        .unwrap_or(default)
}

/// Remove, on `client`, deliveries older than [`KEEP_DAYS`] and codes a day
/// past their expiry, in batches, until a batch is short or `stop` says to.
pub(crate) async fn sweep(
    client: &impl tokio_postgres::GenericClient,
    stop: impl Fn() -> bool,
) -> Result<SweepCounts, tokio_postgres::Error> {
    let mut swept = SweepCounts::default();
    while !stop() {
        let batch = client
            .execute(REMOVE_DELIVERIES, &[&SWEEP_BATCH, &KEEP_DAYS])
            .await?;
        swept.deliveries += batch;
        if batch < SWEEP_BATCH.unsigned_abs() {
            break;
        }
    }
    while !stop() {
        let batch = client.execute(REMOVE_CODES, &[&SWEEP_BATCH]).await?;
        swept.codes += batch;
        if batch < SWEEP_BATCH.unsigned_abs() {
            break;
        }
    }
    Ok(swept)
}

/// Start the loop, or nothing without `notifications.yaml`.
pub async fn spawn(state: SharedState, shutdown: CancellationToken, tasks: &TaskTracker) {
    if state.engine_snapshot().await.notifications.is_none() {
        return;
    }
    tasks.spawn(async move { run(state, shutdown).await });
}

async fn run(state: SharedState, shutdown: CancellationToken) {
    let poll = millis(POLL_VARIABLE, POLL);
    tracing::info!(
        target: "donat::notifications",
        poll_milliseconds = poll.as_millis() as u64,
        "notification delivery started"
    );
    let mut swept_at: Option<Instant> = None;
    loop {
        let engine = state.engine_snapshot().await;
        let mut full = false;
        if let Some(store) = engine.notifications.clone() {
            if swept_at.is_none_or(|at| at.elapsed() >= SWEEP_INTERVAL) {
                swept_at = Some(Instant::now());
                match sweep_once(&engine, &store, &shutdown).await {
                    Ok(SweepCounts {
                        deliveries: 0,
                        codes: 0,
                    }) => {}
                    Ok(SweepCounts { deliveries, codes }) => {
                        tracing::info!(target: "donat::notifications", deliveries, codes, "notifications swept");
                    }
                    Err(error) => {
                        tracing::warn!(target: "donat::notifications", %error, "the notification sweep failed");
                    }
                }
            }
            match pass(&state, &engine, &store, &shutdown).await {
                Ok(claimed) => full = claimed >= BATCH.unsigned_abs(),
                Err(error) => {
                    tracing::warn!(target: "donat::notifications", %error, "a notification pass failed");
                }
            }
        }
        drop(engine);
        if shutdown.is_cancelled() {
            break;
        }
        // A full batch means more may be due now.
        if full {
            continue;
        }
        if !crate::shutdown::idle(poll, &shutdown).await {
            break;
        }
    }
    tracing::info!(target: "donat::notifications", "notification delivery stopped");
}

async fn sweep_once(
    engine: &Engine,
    store: &NotificationStore,
    shutdown: &CancellationToken,
) -> Result<SweepCounts, String> {
    let client = store
        .pool(engine)?
        .get()
        .await
        .map_err(|error| error.to_string())?;
    sweep(&**client, || shutdown.is_cancelled())
        .await
        .map_err(|error| error.to_string())
}

/// One claimed delivery.
struct Claimed {
    id: Uuid,
    channel: String,
    body: String,
    link: Option<String>,
    attempts: i32,
    address: String,
}

/// What one send came to.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Sent,
    /// Refused for now: tried again after the delay.
    Later {
        after: Duration,
        status: i32,
    },
    /// Refused for good, with the provider's status when it answered.
    Failed {
        status: Option<i32>,
    },
    /// No answer: whether it was sent is not known.
    Unknown,
}

/// What a failure means for a delivery on its `attempts`-th attempt.
fn outcome(failure: &ConnectorFailure, attempts: i32, retry: Duration) -> Outcome {
    let status = failure.provider_status().map(i32::from);
    match (failure.class(), status) {
        (ConnectorErrorClass::Http429 | ConnectorErrorClass::Http5xx, Some(status))
            if attempts < MAX_ATTEMPTS =>
        {
            let shift = u32::try_from(attempts.saturating_sub(1))
                .unwrap_or(0)
                .min(16);
            Outcome::Later {
                after: retry.saturating_mul(1 << shift),
                status,
            }
        }
        (_, Some(status)) => Outcome::Failed {
            status: Some(status),
        },
        (ConnectorErrorClass::Transport | ConnectorErrorClass::Timeout, None) => Outcome::Unknown,
        (_, None) => Outcome::Failed { status: None },
    }
}

/// A Telegram chat id as the Bot API takes it: a number when it is one.
fn chat_id(address: &str) -> Json {
    address
        .parse::<i64>()
        .map(Json::from)
        .unwrap_or_else(|_| Json::from(address))
}

/// One pass: claim what is due and send it. Returns how many were claimed.
async fn pass(
    state: &SharedState,
    engine: &Engine,
    store: &NotificationStore,
    shutdown: &CancellationToken,
) -> Result<u64, String> {
    let client = store
        .pool(engine)?
        .get()
        .await
        .map_err(|error| error.to_string())?;
    let base = super::link_base(state, store);
    let timeout = millis(SEND_TIMEOUT_VARIABLE, SEND_TIMEOUT);
    let retry = millis(RETRY_VARIABLE, RETRY);
    let mut claimed = 0;
    // One at a time: a row is marked `unknown` only just before its own send,
    // so a pass that is stopped — drained, killed — leaves every row it did
    // not reach `pending`.
    while claimed < BATCH.unsigned_abs() {
        if shutdown.is_cancelled() {
            break;
        }
        let Some(row) = client
            .query_opt(CLAIM_STATEMENT, &[])
            .await
            .map_err(|error| error.to_string())?
        else {
            break;
        };
        claimed += 1;
        let delivery = Claimed {
            id: row.get("id"),
            channel: row.get("channel"),
            body: row.get("body"),
            link: row.get("link"),
            attempts: row.get("attempts"),
            address: row.get("address"),
        };
        let outcome = send(
            state,
            engine,
            store,
            &delivery,
            base.as_deref(),
            timeout,
            retry,
        )
        .await;
        let recorded = match &outcome {
            Outcome::Sent => client.execute(SENT, &[&delivery.id]).await,
            Outcome::Later { after, status } => {
                let after = i64::try_from(after.as_millis()).unwrap_or(i64::MAX);
                client
                    .execute(RETRY_LATER, &[&delivery.id, &after, status])
                    .await
            }
            Outcome::Failed { status } => client.execute(FAILED, &[&delivery.id, status]).await,
            Outcome::Unknown => Ok(0),
        };
        if let Err(error) = recorded {
            // The row stays `unknown`: it is never sent again.
            tracing::warn!(target: "donat::notifications", id = %delivery.id, %error, "what came of a notification could not be recorded");
        }
    }
    Ok(claimed)
}

async fn send(
    state: &SharedState,
    engine: &Engine,
    store: &NotificationStore,
    delivery: &Claimed,
    base: Option<&str>,
    timeout: Duration,
    retry: Duration,
) -> Outcome {
    // A channel the deployment no longer declares sends nothing.
    let Some((instance, operation)) = store
        .declared
        .channel(&delivery.channel)
        .and_then(|channel| {
            engine
                .metadata
                .connectors
                .iter()
                .find(|instance| instance.name == channel.connector)
        })
        .and_then(|instance| {
            donat_metadata::notifications::notifying_module(&instance.module)
                .map(|operation| (instance.name.clone(), operation))
        })
    else {
        return Outcome::Failed { status: None };
    };
    let url = match (base, &delivery.link) {
        (Some(base), Some(link)) => Some(format!("{base}{link}")),
        _ => None,
    };
    let text = match &url {
        Some(url) => format!("{} {url}", delivery.body),
        None => delivery.body.clone(),
    };
    let input = json!({
        "chat_id": chat_id(&delivery.address),
        "text": text,
        "button_url": url,
    });
    let deadline = tokio::time::Instant::now() + timeout;
    let sent = tokio::time::timeout(
        timeout,
        state.connectors.execute(
            &instance,
            operation,
            input,
            &delivery.id.to_string(),
            deadline,
        ),
    )
    .await;
    match sent {
        Ok(Ok(_)) => Outcome::Sent,
        // No answer in time: whether it was sent is not known.
        Err(_) => {
            tracing::info!(target: "donat::notifications", id = %delivery.id, "a notification had no answer in time");
            Outcome::Unknown
        }
        Ok(Err(failure)) => {
            let outcome = outcome(&failure, delivery.attempts, retry);
            tracing::info!(
                target: "donat::notifications",
                id = %delivery.id,
                class = %failure.class(),
                code = failure.code(),
                status = failure.provider_status(),
                ?outcome,
                "a notification was not sent"
            );
            outcome
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(class: ConnectorErrorClass, status: Option<u16>) -> ConnectorFailure {
        let failure = ConnectorFailure::new(class, "provider_error", "refused");
        match status {
            Some(status) => failure.with_provider_status(status),
            None => failure,
        }
    }

    #[test]
    fn a_refusal_for_now_is_tried_again_up_to_five_times() {
        let retry = Duration::from_millis(100);
        assert_eq!(
            outcome(&failure(ConnectorErrorClass::Http5xx, Some(502)), 1, retry),
            Outcome::Later {
                after: Duration::from_millis(100),
                status: 502
            }
        );
        assert_eq!(
            outcome(&failure(ConnectorErrorClass::Http429, Some(429)), 3, retry),
            Outcome::Later {
                after: Duration::from_millis(400),
                status: 429
            }
        );
        assert_eq!(
            outcome(&failure(ConnectorErrorClass::Http5xx, Some(503)), 5, retry),
            Outcome::Failed { status: Some(503) }
        );
    }

    #[test]
    fn a_refusal_for_good_fails_and_no_answer_is_unknown() {
        let retry = Duration::from_millis(100);
        assert_eq!(
            outcome(
                &failure(ConnectorErrorClass::Authentication, Some(403)),
                1,
                retry
            ),
            Outcome::Failed { status: Some(403) }
        );
        assert_eq!(
            outcome(&failure(ConnectorErrorClass::Timeout, None), 1, retry),
            Outcome::Unknown
        );
        assert_eq!(
            outcome(&failure(ConnectorErrorClass::Transport, None), 1, retry),
            Outcome::Unknown
        );
        assert_eq!(
            outcome(&failure(ConnectorErrorClass::Invariant, None), 1, retry),
            Outcome::Failed { status: None }
        );
    }

    #[test]
    fn a_chat_id_is_a_number_when_it_is_one() {
        assert_eq!(chat_id("-1001"), json!(-1001));
        assert_eq!(chat_id("@channel"), json!("@channel"));
    }

    #[test]
    fn the_delivery_statements() {
        insta::assert_snapshot!("notify_claim", CLAIM_STATEMENT);
        insta::assert_snapshot!("notify_remove_deliveries", REMOVE_DELIVERIES);
    }
}
