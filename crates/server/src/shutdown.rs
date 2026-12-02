//! Stopping on purpose.
//!
//! A rolling deployment sends `SIGTERM` and then waits. Without an answer to
//! it the process dies where it stands: requests in flight become transport
//! errors their callers cannot distinguish from a network fault, and a durable
//! activity that had just taken a lease keeps it until the lease expires,
//! which is the one thing [[002-durable-process-operational-contracts]] asks a
//! deployment to avoid ("a rolling deployment must drain or fence
//! incompatible workers").
//!
//! Stopping happens in two phases, because a load balancer needs to be told
//! before it is true. On the signal the process reports itself **not ready**
//! and keeps serving; only after `DONAT_SHUTDOWN_READINESS_DELAY_SECONDS` does
//! it stop accepting. Without that gap the listener closes while the balancer
//! still believes in this replica, and every request it routes in the meantime
//! is refused at the socket — the connections in flight are drained politely
//! and the arriving ones are dropped on the floor, which is a strange way to
//! finish a deploy.
//!
//! After the gap the HTTP server stops accepting and finishes what it has; the
//! background workers finish the item they are on and decline to claim
//! another. Both share one bound — a drain that never ends is a deploy that
//! never finishes — after which the process exits regardless. So the longest
//! a stop takes is the readiness delay plus the grace, and that sum is what an
//! orchestrator's own grace period has to exceed.

use std::future::Future;
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

/// Kubernetes' default `terminationGracePeriodSeconds`: what a manifest that
/// does not set one gives the process before `SIGKILL`.
pub const KUBERNETES_DEFAULT_GRACE_SECONDS: u64 = 30;

/// Headroom the defaults leave inside [`KUBERNETES_DEFAULT_GRACE_SECONDS`].
///
/// The engine's clock starts when it receives `SIGTERM`, the orchestrator's
/// when it decides to stop the pod; a `preStop` hook, a slow signal delivery
/// and the process's own exit all come out of the difference. Defaults that
/// add up to exactly the orchestrator's period race `SIGKILL` on every stop.
pub const DEFAULT_HEADROOM_SECONDS: u64 = 10;

/// How long the deployment gets to finish what it started once the listener
/// has closed: the requests still in flight and the item each worker holds.
///
/// With the readiness delay this leaves [`DEFAULT_HEADROOM_SECONDS`] inside
/// Kubernetes' default 30 s, so the drain completes before `SIGKILL` arrives
/// rather than being cut off by it. Fifteen seconds is still half of the
/// default statement ceiling: an item that needs longer is one the process
/// cannot finish on a stop, and its lease expires for another replica.
const DEFAULT_DRAIN_SECONDS: u64 = 15;

/// How long the process keeps serving after saying it is not ready.
///
/// Long enough for a balancer polling readiness on the usual few-second
/// interval to notice and take this replica out of rotation, short enough to
/// leave most of the grace period for the drain itself.
const DEFAULT_READINESS_DELAY_SECONDS: u64 = 5;

pub fn parse_readiness_delay(raw: Option<&str>) -> Duration {
    let seconds = raw
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_READINESS_DELAY_SECONDS);
    Duration::from_secs(seconds)
}

pub fn readiness_delay() -> Duration {
    parse_readiness_delay(
        std::env::var("DONAT_SHUTDOWN_READINESS_DELAY_SECONDS")
            .ok()
            .as_deref(),
    )
}

pub fn parse_drain_grace(raw: Option<&str>) -> Duration {
    let seconds = raw
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_DRAIN_SECONDS);
    Duration::from_secs(seconds)
}

pub fn drain_grace() -> Duration {
    parse_drain_grace(
        std::env::var("DONAT_SHUTDOWN_GRACE_SECONDS")
            .ok()
            .as_deref(),
    )
}

/// Set when the process stops to start again on a release that changes what
/// start-up builds (spec 022): it then exits with [`RESTART_EXIT_CODE`], so
/// a supervisor that restarts only on failure starts it again too.
pub static RESTART_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// `EX_TEMPFAIL`: stopped on purpose, to be started again.
pub const RESTART_EXIT_CODE: i32 = 75;

/// The exit code of a process that stopped: [`RESTART_EXIT_CODE`] when it
/// stopped to start again, `0` otherwise.
pub fn exit_code() -> i32 {
    if RESTART_REQUESTED.load(std::sync::atomic::Ordering::SeqCst) {
        RESTART_EXIT_CODE
    } else {
        0
    }
}

/// The two phases of stopping.
///
/// `draining` is cancelled the moment the signal arrives, and is what the
/// readiness route reports. `stopping` follows after the readiness delay, and
/// is what actually closes the listener and stands the workers down.
#[derive(Clone)]
pub struct Shutdown {
    pub draining: CancellationToken,
    pub stopping: CancellationToken,
}

impl Default for Shutdown {
    fn default() -> Self {
        Self::new()
    }
}

impl Shutdown {
    pub fn new() -> Self {
        Self {
            draining: CancellationToken::new(),
            stopping: CancellationToken::new(),
        }
    }

    /// Whether this process still wants traffic.
    pub fn is_ready(&self) -> bool {
        !self.draining.is_cancelled()
    }

    /// Begin the sequence without waiting for a signal. Used by tests, and by
    /// any caller that already knows the process is going away.
    pub fn begin(&self, readiness_delay: Duration) {
        let phases = self.clone();
        tokio::spawn(async move { phases.run(readiness_delay).await });
    }

    async fn run(self, readiness_delay: Duration) {
        self.draining.cancel();
        tracing::info!(
            target: "donat::shutdown",
            readiness_delay_seconds = readiness_delay.as_secs(),
            "reporting not ready; still serving so the balancer can take this replica out"
        );
        tokio::time::sleep(readiness_delay).await;
        tracing::info!(target: "donat::shutdown", "draining in-flight work");
        self.stopping.cancel();
    }
}

/// Start the two-phase stop when the deployment asks this process to stop.
///
/// `SIGTERM` is what an orchestrator sends; `SIGINT` is what a terminal sends.
/// Both mean the same thing here.
pub fn on_signal(shutdown: Shutdown, readiness_delay: Duration) {
    tokio::spawn(async move {
        let reason = wait_for_signal().await;
        tracing::info!(target: "donat::shutdown", reason, "stopping");
        shutdown.run(readiness_delay).await;
    });
}

#[cfg(unix)]
async fn wait_for_signal() -> &'static str {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = match signal(SignalKind::terminate()) {
        Ok(stream) => stream,
        Err(error) => {
            tracing::warn!(target: "donat::shutdown", %error, "cannot listen for SIGTERM");
            // Still honour Ctrl-C rather than leaving the process unstoppable.
            let _ = tokio::signal::ctrl_c().await;
            return "SIGINT";
        }
    };
    tokio::select! {
        _ = terminate.recv() => "SIGTERM",
        _ = tokio::signal::ctrl_c() => "SIGINT",
    }
}

#[cfg(not(unix))]
async fn wait_for_signal() -> &'static str {
    let _ = tokio::signal::ctrl_c().await;
    "SIGINT"
}

/// Wait out a polling interval, unless the deployment is stopping.
///
/// Returns `false` when the caller should return instead of asking for more
/// work. Background loops use this in place of a bare sleep so that stopping
/// does not have to wait out a full interval first.
pub async fn idle(interval: Duration, shutdown: &CancellationToken) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(interval) => !shutdown.is_cancelled(),
        _ = shutdown.cancelled() => false,
    }
}

/// What a stop managed to finish within its grace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drained {
    /// Every request in flight when the listener closed was answered.
    pub requests: bool,
    /// Every background worker finished the item it held.
    pub workers: bool,
    /// What runs once the requests are answered (the journal's last flush)
    /// finished.
    pub after_requests: bool,
}

/// Run `server` until it ends, and once `stopping` fires give it and the
/// `workers` one shared `grace` to finish, then return regardless.
///
/// The requests in flight and the background items drain at the same time,
/// against the same deadline, which starts when the listener closes. Waiting
/// for the requests first and only then starting the workers' clock would
/// make a stop last the readiness delay plus however long the slowest request
/// took plus the grace — a sum no orchestrator's grace period can be sized
/// against.
///
/// `after_requests` runs once the requests in flight are answered (or the
/// grace runs out on them), beside the workers' wait and under the same
/// deadline: the calls those last requests made are written, and a worker
/// slow to drain cannot cost them.
pub async fn drain<S, A>(
    server: S,
    stopping: &CancellationToken,
    grace: Duration,
    workers: &TaskTracker,
    after_requests: A,
) -> std::io::Result<Drained>
where
    S: Future<Output = std::io::Result<()>>,
    A: Future<Output = ()>,
{
    tokio::pin!(server);
    let (deadline, requests) = tokio::select! {
        result = &mut server => {
            // The server ended without being asked to. The workers have not
            // been told yet, and waiting for them without telling them would
            // spend the whole grace on work they go on claiming.
            stopping.cancel();
            result?;
            (tokio::time::Instant::now() + grace, true)
        }
        _ = stopping.cancelled() => {
            let deadline = tokio::time::Instant::now() + grace;
            match tokio::time::timeout_at(deadline, &mut server).await {
                Ok(result) => {
                    result?;
                    (deadline, true)
                }
                Err(_) => (deadline, false),
            }
        }
    };
    let (workers, after_requests) = tokio::join!(
        tokio::time::timeout_at(deadline, workers.wait()),
        tokio::time::timeout_at(deadline, after_requests),
    );
    Ok(Drained {
        requests,
        workers: workers.is_ok(),
        after_requests: after_requests.is_ok(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The defaults are what a bare manifest gets, and a bare manifest gets
    /// Kubernetes' 30 s before `SIGKILL`. Delay and grace together must leave
    /// room inside it, or every stop races the kill.
    #[test]
    fn the_defaults_leave_headroom_inside_kubernetes_default_grace() {
        let stop = parse_readiness_delay(None) + parse_drain_grace(None);
        assert!(
            stop + Duration::from_secs(DEFAULT_HEADROOM_SECONDS)
                <= Duration::from_secs(KUBERNETES_DEFAULT_GRACE_SECONDS),
            "a default stop takes {stop:?}, leaving less than {DEFAULT_HEADROOM_SECONDS}s of \
             Kubernetes' {KUBERNETES_DEFAULT_GRACE_SECONDS}s"
        );
        assert!(
            parse_readiness_delay(None) > Duration::ZERO,
            "the balancer still needs a moment to see the replica go"
        );
    }

    /// A request that outlives the grace does not hold the process past it,
    /// and the workers' clock is the same clock — not a second grace that
    /// starts once the requests are done.
    #[tokio::test(start_paused = true)]
    async fn requests_and_workers_share_one_grace() {
        let stopping = CancellationToken::new();
        let workers = TaskTracker::new();
        workers.spawn(tokio::time::sleep(Duration::from_secs(60)));
        workers.close();
        let server = {
            let stopping = stopping.clone();
            async move {
                stopping.cancelled().await;
                // A request still being answered long after the listener
                // closed.
                tokio::time::sleep(Duration::from_secs(60)).await;
                Ok(())
            }
        };
        stopping.cancel();
        let started = tokio::time::Instant::now();
        let drained = drain(
            server,
            &stopping,
            Duration::from_secs(15),
            &workers,
            tokio::time::sleep(Duration::from_secs(60)),
        )
        .await
        .expect("the server did not fail");
        assert_eq!(
            drained,
            Drained {
                requests: false,
                workers: false,
                after_requests: false
            }
        );
        assert_eq!(started.elapsed(), Duration::from_secs(15));
    }

    /// What finishes in time is reported as finished, and the drain does not
    /// wait out the grace once there is nothing left.
    #[tokio::test(start_paused = true)]
    async fn a_drain_that_finishes_returns_at_once() {
        let stopping = CancellationToken::new();
        let workers = TaskTracker::new();
        workers.spawn(tokio::time::sleep(Duration::from_secs(2)));
        workers.close();
        let server = {
            let stopping = stopping.clone();
            async move {
                stopping.cancelled().await;
                tokio::time::sleep(Duration::from_secs(1)).await;
                Ok(())
            }
        };
        stopping.cancel();
        let started = tokio::time::Instant::now();
        let drained = drain(
            server,
            &stopping,
            Duration::from_secs(15),
            &workers,
            tokio::time::sleep(Duration::from_millis(500)),
        )
        .await
        .expect("the server did not fail");
        assert_eq!(
            drained,
            Drained {
                requests: true,
                workers: true,
                after_requests: true
            }
        );
        assert_eq!(started.elapsed(), Duration::from_secs(2));
    }

    /// The order is the whole point: report not ready first, keep serving, and
    /// only then close the listener. Reversed, the balancer routes into a
    /// socket that is already refusing.
    #[tokio::test]
    async fn readiness_falls_before_the_listener_closes() {
        let shutdown = Shutdown::new();
        assert!(shutdown.is_ready());

        shutdown.begin(Duration::from_millis(150));

        shutdown.draining.cancelled().await;
        assert!(
            !shutdown.is_ready(),
            "readiness must fall as soon as the signal arrives"
        );
        assert!(
            !shutdown.stopping.is_cancelled(),
            "the listener must stay open while the balancer reacts"
        );

        tokio::time::timeout(Duration::from_secs(5), shutdown.stopping.cancelled())
            .await
            .expect("the listener closes once the delay has passed");
    }

    /// A deployment that fronts the engine with something other than a polling
    /// balancer can ask for the old behaviour.
    #[tokio::test]
    async fn a_zero_delay_stops_immediately() {
        let shutdown = Shutdown::new();
        shutdown.begin(Duration::ZERO);
        tokio::time::timeout(Duration::from_secs(5), shutdown.stopping.cancelled())
            .await
            .expect("a zero delay does not hold the listener open");
    }

    #[test]
    fn readiness_delay_defaults_and_parses() {
        assert_eq!(parse_readiness_delay(None), Duration::from_secs(5));
        assert_eq!(parse_readiness_delay(Some(" 2 ")), Duration::from_secs(2));
        assert_eq!(parse_readiness_delay(Some("0")), Duration::ZERO);
        assert_eq!(parse_readiness_delay(Some("soon")), Duration::from_secs(5));
    }

    #[test]
    fn drain_grace_defaults_and_parses() {
        assert_eq!(parse_drain_grace(None), Duration::from_secs(15));
        assert_eq!(parse_drain_grace(Some(" 5 ")), Duration::from_secs(5));
        // "Do not wait" is a legitimate deployment choice.
        assert_eq!(parse_drain_grace(Some("0")), Duration::ZERO);
        // Anything unreadable keeps the default rather than becoming zero.
        assert_eq!(parse_drain_grace(Some("soon")), Duration::from_secs(15));
    }

    /// A stopping deployment must not wait out the interval it happened to be
    /// sleeping through — that is the difference between a drain and a stall.
    #[tokio::test]
    async fn idle_returns_immediately_once_cancelled() {
        let token = CancellationToken::new();
        assert!(idle(Duration::from_millis(1), &token).await);

        token.cancel();
        let started = std::time::Instant::now();
        assert!(!idle(Duration::from_secs(30), &token).await);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "a cancelled idle must not wait out its interval"
        );
    }
}
