---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[operations]]"
---

# What the engine counts and traces is pushed to a collector it is told of

Amends [[operations/decisions/011-what-the-engine-counts-is-served-on-a-port-of-its-own]].

## Context

ADR 011 served the engine's counts for a scrape on a port of its own and
said: no traces yet; an OTLP trace exporter is a later decision. Roadmap
item 8 ([[platform/research-roadmap-after-agent-features]]) asked for both a
`/metrics` endpoint and an OTLP exporter. Teams that run an OpenTelemetry
Collector, a Datadog Agent or Grafana Alloy as the cluster's one intake want
to configure an address once and receive spans as well as counts, without a
scrape job per service. Spans are what tells them where a slow call spent its
time: in the engine, in its one SQL statement, or in an upstream it called.

ADR 011 turned the `opentelemetry` and `prometheus` crates down for their
build cost, and that reason still holds.

## Decision

**A push to one collector, configured by environment only.**
`DONAT_OTLP_ENDPOINT` (`http://otel-collector:4318`) turns it on; unset, the
engine records no spans and pushes nothing. `DONAT_OTLP_HEADERS`
(`name=value,…`, values percent-decoded as `OTEL_EXPORTER_OTLP_HEADERS` is,
so a comma inside one is `%2C`; a value may be a secret reference read at
start-up, ADR 012; a refusal never repeats a value),
`DONAT_OTLP_SERVICE_NAME` (`donat`) and `DONAT_OTLP_INTERVAL_SECONDS` (30) are
optional, and are refused without an endpoint. The endpoint is an http(s)
origin with no path, user or query: the engine adds `/v1/metrics` and
`/v1/traces`. `validate` and the boot refuse anything else with a sentence,
through the same function (`crates/server/src/otlp/mod.rs`), as ADR 009 asks.

**OTLP/HTTP with JSON encoding, written with `serde_json` and sent with
`reqwest`.** The engine already links both. The encoding is the protobuf JSON
mapping with OTLP's deviations: hex `traceId`/`spanId`, integer enums, 64-bit
integers as strings. gRPC and protobuf would need `tonic`/`prost`; every
collector named above accepts OTLP/HTTP JSON on 4318.

**Metrics are the families `/metrics` serves, under the same names and
labels**, as cumulative sums and a cumulative histogram from the process's
start. `service.instance.id` is a per-process id, so two replicas' cumulative
series are never merged by the collector. Two families are added for the
exporter itself, in both outputs, only once they have a value:
`donat_otlp_export_failures_total{signal}` and
`donat_otlp_spans_dropped_total{reason}` (`queue_full`, `export_failed`).

**One server span per routed HTTP request, a client span per SQL statement
and per outbound call made inside it.** The request span is named
`{method} {route template}` (it runs after routing, so `/api/rest/{*path}`,
never the path a caller typed) and carries the method, the route, the status,
and, for a data surface, the surface and the role. A method outside the
standard set is `_OTHER`. A request whose future is dropped before it is
answered (the caller left, the deadline cut it off) is still recorded, as an
error without a status, so its children are not orphaned. A query span, and a
Postgres mutation statement, carries `db.system.name` and whether it was a
query or a mutation. A SQLite or MySQL mutation, which runs several statements
in one transaction, gets one span for the transaction. An upstream MCP call,
an action handler and a remote schema each get a client span with the method,
the host and the status. The host is the one the metadata declares: an
action's span takes it from the handler before a `request_transform` runs,
because a transformed `url` may be built from session variables or the
caller's input. Three kinds of request are not traced. `/healthz` and
`/readyz`, because an orchestrator probes them every few seconds on every
replica. A path no route matched, which anybody can send by the thousand
without signing in, and which would push real requests out of the queue. The
parent is found through a task-local the request middleware sets, so nothing
threads a context through call sites. Code
that runs outside a request (cron, event delivery, Process workers, which
is where connector calls run) has no parent and records no span.

**A caller's W3C `traceparent` is continued, and decides sampling**: the
engine is parent-based, as the W3C recommendation and the OpenTelemetry
default sampler are. A valid header gives the request its trace id and its
parent span, and its `sampled` flag decides whether the request is recorded at
all. A clear flag records nothing, children included. Anything that is not a
valid `traceparent` starts a new, sampled trace. The header is not
authenticated, so any caller, signed in or not, can do three things with it.
It can put its requests into a trace id of its choosing, including one another
system uses. It can name any span as their parent. It can keep its own
requests out of the engine's traces by clearing the flag. None of these
reaches data or counts: the metrics count every request whatever the header
says, and a span carries only what the engine would record anyway. A
deployment that needs every request traced regardless of the caller must strip
`traceparent` at its edge.

**Labels and attributes are bounded the way ADR 011 bounds labels.** A span
never carries query text, variables, a token, a claim other than the role, a
raw path or query string, or a tool's arguments. The conformance case asserts
that none of these reach the collector.

**Nothing waits on telemetry.** Finished spans go to a bounded queue (4096);
a full queue drops and counts. One drainable loop
(`crate::shutdown::idle`, ADR 001) pushes the counts every interval. It pushes
spans every 5 seconds, as the OpenTelemetry batch processor's default delay,
or as soon as 512 are queued. A flush sends at most what was queued when it
began, in pushes of 512 (so at most eight). The counts go first when they are
due, so a slow collector and steady traffic cannot make them late. A stop that
begins mid-flush abandons it, and the spans it held are counted as dropped. On
a stop the loop waits until the listener has answered its last requests, then
pushes once more. That last push has three quarters of the drain's grace: a
collector that accepts and never answers cannot cost a stop the whole grace,
and the drain can still say it finished. A failed push is a warning naming the
signal and why (never a header value), a count, and, for spans, a drop. It is
not retried, because a collector that is down would otherwise grow the
engine's memory.

**The chart** adds `otlp.endpoint`, `otlp.headersSecret` (a Secret key holding
`DONAT_OTLP_HEADERS`), `otlp.serviceName` and `otlp.intervalSeconds`. It sets
the variables in every container, so the validate step checks what `serve`
will read. It refuses `env.DONAT_OTLP_*`, an endpoint that is not http(s) or
has a path, and headers without an endpoint (`scripts/check_helm_chart.py`).
It reads the scheme in any case, as the engine does, and treats a blank
endpoint as off.

## Alternatives

| Option | Why Not |
|--------|---------|
| The `opentelemetry` + `opentelemetry-otlp` crates and `tracing-opentelemetry` | The build cost ADR 011 declined, plus a second subscriber layer whose span fields would have to be audited for what a caller typed. Five metric families and one span shape do not need a client library. |
| OTLP/gRPC or protobuf over HTTP | Needs `tonic`/`prost` and generated code. JSON over HTTP is accepted by every intake named in the context. |
| Export `tracing` spans through a subscriber layer | Only one `tracing` span exists (the request's log span). A layer would turn every future log span into exported telemetry by default, and the role and status are known after the span opens. An explicit task-local context keeps what is exported a deliberate list. |
| Retry a failed push, or keep spans until the collector is back | Unbounded memory while a collector is down. A cumulative metric loses nothing by a missed push, and a dropped span is counted. |
| Propagate `traceparent` to upstreams and action handlers | Useful, but it changes what the engine sends to third parties. It is a later, separate decision. **Taken 2026-11-30, see the amendment below.** |
| Spans for connector calls in Process workers | A worker step is not a request. It has no parent span and would start a trace per step. The journal and `donat process inspect` already cover it. |

## Consequences

- A deployment gets traces by setting one variable, and a Collector, a Datadog
  Agent or Alloy needs no scrape job for the engine.
- `/metrics` is unchanged for a deployment that pushes nothing. The pull port
  and the push can run side by side and report the same numbers.
- Spans are per request on the HTTP surfaces. A websocket subscription records
  only its upgrade, and background work records none.
- A span per statement adds one allocation and two clock reads when the push
  is on, and one atomic load when it is off.
- A caller decides whether its own requests are traced (above). The counts do
  not depend on it.
- Counts and spans are per process, as in ADR 011. The collector separates
  replicas by `service.instance.id`.

## Amended 2026-11-30: `traceparent` goes on to the calls the engine makes

The table above left propagation for a separate decision. Roadmap item 8 had
nothing else left. A company that traces its own MCP servers and action
handlers sees each call from donat as the root of a new trace, cut off from
the request that made it. This amendment links the two.

**What is sent.** An outbound call that has a client span (an MCP upstream
message, an action handler, a remote schema forward) carries
`traceparent: 00-<trace id>-<client span id>-01`. The span id is the one the
collector receives for that call, so the callee's server span sits under the
engine's client span, which sits under the request's server span. Nothing else
of the trace context goes on. A caller's `tracestate` is not forwarded,
because the engine is not the vendor that wrote it and cannot say whether it
still holds after the engine's span. `baggage` is never sent: it is whatever
the caller wrote, and the callee is a third party. The forwarding lists
(`forward_client_headers`) never included these headers, and that does not
change.

**When.** Only while the push is on (`DONAT_OTLP_ENDPOINT`) and the request is
recorded. The header is the client span's own id, so a request that records
nothing has no span to name. With export off, a probe, an unmatched path, or a
caller whose `traceparent` has the sampled flag clear, nothing is added and
the call is sent as before. `/mcp` ignores the trace context in front of
it, so an MCP request always starts the engine's own trace, and its
upstream messages continue that trace. (It refused those headers until
2026-12-01; a load balancer or mesh that sets them on every request then
refused every deployment behind it.)

**A deployment may switch it off.** Set `DONAT_OTLP_PROPAGATE=false` (chart:
`otlp.propagate: false`). The spans are still recorded and pushed; only the
header stops. The default is `true` when export is on. Only `true` or `false`
is accepted: `validate` and the boot refuse any other value, and refuse the
variable without an endpoint, through the same `config_from` as the other
OTLP variables. The chart's schema refuses a non-boolean, and
`scripts/check_helm_chart.py` has a case for it.

**A declared `traceparent` wins.** The header is added to the built request
only if no `traceparent` is already there. An action's `headers` and the
headers its `request_transform` builds are the deployment's declaration. If
either names `traceparent`, that value is sent as declared and the engine
adds nothing (`ChildSpan::send` in `crates/server/src/otlp/trace.rs`).
Header names are matched in any case, so `TraceParent` counts as declared.
An action header declared with `value_from_env` whose variable is unset is
dropped, as every such header is (`cron::resolve_headers`). In that case
nothing is declared any more, and the engine adds its own `traceparent`.
An MCP upstream's credential header is declared too, and gets the same check.

**Connector calls in Process workers send nothing.** A worker step has no
request span, so it has no client span to name. Giving each activity attempt a
span in a new trace was considered and turned down. It would start an
unconnected trace per attempt, which is what the "Spans for connector calls"
row above declined, and it would not link back to the request that started
the Process either, which may be days old. The journal and
`donat process inspect` remain the record of a Process. Actions that cron or
event triggers `invoke`, and gateway calls sent outside a request, are the
same case: no span, no header.

**No credential, and no undeclared host.** The header carries two random ids
and a flag. It names no person, role or tenant, and it carries nothing a
collector does not already receive. It goes only where the call was already
going: the MCP upstream's `url` and the remote schema's `url` from metadata,
and the action's handler, or the URL its declared transform builds. Each is a
destination the deployment declared. The engine adds no request to a host it
was not already calling. Actions and remote schemas share a client that
follows redirects (reqwest's default, up to ten). So the header can reach a
redirect target the handler names, as the declared credential headers already
can. The MCP gateway follows no redirects.

**Alternatives for the amendment**

| Option | Why Not |
|--------|---------|
| Forward the caller's `traceparent` unchanged | The callee's parent would be the caller's span and not the engine's call, so the engine's time would vanish from the trace. Its client span id is the right parent. |
| Forward `tracestate` and `baggage` too | `tracestate` belongs to the vendor that wrote it. `baggage` is free text from an unauthenticated header, sent on to a third party. |
| Send `traceparent` with the sampled flag clear for an unrecorded request | It would name a span that does not exist. A callee that samples on its own gets a root, as before. |
| Overwrite a declared `traceparent` | The declaration is the deployment's word about what that handler is sent. A handler that needs a fixed trace (a test double, a vendor's correlation id) keeps it. |
| A span per connector attempt, in a new trace | A trace per step with no parent, which this ADR already turned down, for one header. |

Consequences: a company's MCP servers, action handlers and GraphQL services see
donat's calls inside the caller's trace. A deployment that must not tell
third parties anything about its traces sets `DONAT_OTLP_PROPAGATE=false`.
With export off, outbound requests are byte-for-byte what they were.
