---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[operations]]"
---

# A secret reference may be read again, and a credential is read where it is used

Amends [[012-a-credential-may-be-a-reference-read-from-a-secret-store-at-start-up]].

## Context

ADR 012 reads every `vault://`, `awssm://`, `azkv://` and `gcpsm://` reference
once, before the runtime starts a thread, and writes the secrets into the
process environment. It made rotation a restart, and left "re-reading in a
background loop" as a later decision, for a store whose lease is shorter than a
deployment's life. A platform team that rotates an upstream's API key weekly,
or a Vault engine that issues short-lived values, wants the next call to carry
the new value without a rollout.

The environment cannot be written again: other threads read it. And the
engine read many credentials through `std::env::var` at the moment of use — an
MCP upstream's header, an action's, cron or event trigger's `value_from_env`
header, an inbound REST endpoint's shared secret — while others were consumed
at start-up: the connector registry compiled each instance's secrets into it,
the OTLP exporter built its header map, the database pools, the session key and
`DONAT_CREDENTIAL_KEY` were read once.

## Decision

**Opt-in.** `DONAT_SECRETS_REFRESH_SECONDS` turns it on (chart:
`secrets.refreshSeconds`). Unset or empty is off: ADR 012 unchanged. Set, it is
a whole number of seconds, 1 or more; anything else is refused by `validate`
and by the boot, naming the variable and never the value. 60 or more is
recommended, and the start-up log warns below that.

**A drainable loop reads every reference again** with the same code and the
same sign-in as start-up (`crates/server/src/secrets/refresh.rs`): each
variable the start-up resolution read, and each OTLP header value that was a
reference (`DONAT_OTLP_HEADERS[authorization]`). It waits with
`shutdown::idle`, its first pass is one interval after start-up, and a pass in
progress when the stop begins is abandoned. What it reads goes into one
process-wide store, a `RwLock` map of variable → value with a rotation count
per variable and a generation for all of them. **The environment is never
written again.**

Each reference is read on its own (`secrets::resolve_each`): one that fails
does not hold back the others, and a store that refuses the sign-in is the
answer of each reference it holds.

- **A reference that cannot be read keeps its last good value.** The warning
  names the variable and the reason — never a value — and
  `donat_secret_refresh_failures_total{variable}` counts it.
- **A value that changed** is held, logged by variable, and counted in
  `donat_secret_rotations_total{variable}`. A value read again unchanged is
  nothing.
- Both families are on the `/metrics` registry and pushed over OTLP
  (ADR 011, 013). Every variable the loop reads is a series from the start, at
  0, so the first failure is an increase a rule sees. Labels are variable
  names, which the deployment declares: bounded.
- A Vault token a pass logged in for (AppRole, Kubernetes) is revoked when the
  pass ends (`auth/token/revoke-self`, best effort) — except a pass a stop
  abandons, whose token lives until its TTL. Without it a loop running every
  few minutes would leave thousands of live tokens per day in Vault until
  their TTL. A `VAULT_TOKEN` given to the engine is not its to revoke; the
  start-up resolution of ADR 012 is unchanged and revokes nothing.

**Every credential read where it is used goes through `secrets::current(name)`**:
the value the loop last read, else the environment. So with no loop, or for a
variable that is not a reference, it is exactly the old read. Converted:

| Reader | Takes a rotated value |
|---|---|
| MCP gateway `credential.header` (`header_auth`, per call and per `donat mcp pin`) | on the next call |
| `value_from_env` headers of actions, cron triggers and event triggers (`cron::resolve_headers`) | on the next delivery |
| an event trigger's `webhook_from_env`, a remote schema's `url_from_env` and `{{VAR}}` URL templates | on the next request |
| an inbound REST endpoint's shared secret or signing secret (`endpoint_auth`) | on the next request |
| a connector instance's `headers`, `secret_key`, `webhook_secret` and `secrets.*` | on the next request or delivery — see below |
| an OTLP header whose own value in `DONAT_OTLP_HEADERS` is a reference | on the next push |

**A connector instance is compiled again after a rotation.** The registry
compiles each instance once, with its secrets inside it — a hundred modules
take their credential as a value, and the SDK's `Secret` is deliberately
unreadable outside its auth plans. Rather than change every module to read
lazily, the registry keeps the metadata it was compiled from, and
`ConnectorRegistry::live_instance` gives a request (and a verified inbound
webhook) the instance compiled with the variables as they are now: the start-up
one while none of its credential fields (`headers`, `secret_key`,
`webhook_secret`, `secrets.*`) has rotated — one atomic load, no lock — and
otherwise one compiled again, once per rotation (under a write lock, so
concurrent callers take one compile), with the same module function. An
instance that cannot be compiled with the rotated value (a header value with a
line break) keeps the one it had, and the log names the instance and the
reason. What the registry says about an instance besides its requests —
operation specs, configuration fingerprints — stays the start-up instance's:
none of it depends on a credential, and a connector's `base_url` is read from
the environment and keeps its start-up value, so the endpoint fingerprint a
process journals cannot move under it.

**What still takes a restart** is what the engine consumes once, before it
serves: a database URL and its pool (`DONAT_DATABASE_URL`, a source's
`from_env`, a ClickHouse `getEnvironmentVariable("…")` template), the session
signing key (`DONAT_AUTH_SESSION_KEY`), `DONAT_CREDENTIAL_KEY`,
`DONAT_GRAPHQL_JWT_SECRET`, sign-in client secrets (`DONAT_SSO_*`), TLS
material, file storage's keys, a connector's `base_url`, every OAuth2 client
identity (a connector instance's or an MCP upstream's `oauth2`), and
`DONAT_OTLP_HEADERS` when the whole variable is one reference (as
`otlp.headersSecret` usually provides it: put the reference in the header's
value instead). When the loop is on and any of them is a reference, the
start-up log names them ("read once, at start-up: a change to them takes a
restart"), and a pass that finds one of them changed counts the rotation and
warns that it takes a restart. The rule
(`secrets::refresh::read_once_at_start_up`): every `DONAT_*` variable is the
engine's own setting and read at start-up unless a declaration names it for
use; plus the metadata's database, storage, `base_url`, `oauth2` and template
variables.

**OAuth2 tokens are unchanged.** They are sealed rows in
`donat.connector_credential`, refreshed on use under a row lock (declarative-saas
ADR 041, 043) — a different mechanism, already without a restart.

**The store's own sign-in is read as at start-up, every pass.** A Kubernetes or
web-identity token file is read again each time (the kubelet rotates it); a
`VAULT_TOKEN` or AppRole secret in the environment is the start-up one, and one
that expires makes every pass fail — counted, logged, last values kept — until
a restart gives it a new one.

## Alternatives

| Option | Why not |
|---|---|
| An interval floor of 60 s, with a test-only override for the conformance case | A second knob that turns a production rule off is one somebody sets in production. Every other interval the engine reads (`DONAT_CRON_POLL_SECONDS`, `DONAT_EVENTS_POLL_SECONDS`, `DONAT_OTLP_INTERVAL_SECONDS`) takes 1 and up; the cost of a short one — a sign-in and a read per reference per pass — is the deployment's to choose, is warned about, and with the Vault token revoked per pass it no longer accumulates anything in the store. The conformance case runs the real minimum. |
| Refuse `DONAT_SECRETS_REFRESH_SECONDS` when no variable is a reference (ADR 006: a setting that does nothing is refused) | The chart cannot see inside a Kubernetes Secret, so it could not refuse it the way the engine would (ADR 008); a chart default that boots in one environment and is refused in the next is worse. It is a warning naming the variable. |
| Write the environment again from the loop | Not sound once other threads exist: `setenv` races every `getenv`, in Rust and in the C libraries under it. |
| Make the connector SDK's `Secret` a lazy lookup | Touches every module's construction and the SDK's one place that may expose a secret, to save a recompile that happens once per rotation. |
| Swap the whole `ConnectorRegistry` behind an `ArcSwap` | Processes, the webhook route and the credential seam all hold the registry or borrow from it; recompiling one instance in place behind `live_instance` leaves every holder unchanged. |
| Re-resolve only on failure (a `401` triggers a read) | A provider that answers `401` to an old key after rotation is one case; a header an upstream merely logs, or a store that rotates before the old key expires, would never be read again. A timer is the predictable one. |

## Consequences

- A rotated upstream key, action or trigger header, connector key, inbound
  endpoint secret or OTLP header reaches the next call within one interval and
  with no restart. `crates/conformance/tests/it/secret_rotation.rs` proves it
  against a stub Vault with the engine at a 1 s interval: the next MCP call
  carries the new bearer; a failing store keeps it and counts the failure; a
  stop with an hour-long interval and a two-minute grace exits at once. Unit
  tests prove the same for a connector request sent through
  `ConnectorRegistry::execute` to a local stub, a Stripe webhook verified with
  a rotated signing secret, and an OTLP push.
- A connector registry keeps one copy of the metadata it was compiled from,
  whether or not the loop is on: a clone per build, which is cheap beside the
  build itself, and keeps the registry independent of a setting it would
  otherwise have to read.
- `std::env::var` at a credential's point of use is now a defect: it would
  keep the start-up value for the life of the process. New per-use readers
  call `secrets::current`.
- A secret held in a value the engine compiled at start-up and does not
  recompile (the list above) still needs a rollout, and the log says which.
- Rotation between replicas is not simultaneous: each reads on its own timer,
  so for up to one interval two replicas may send different values. A
  provider that invalidates the old key the moment the new one exists needs
  the overlap its rotation scheme already gives (two keys valid at once), or a
  rollout.
