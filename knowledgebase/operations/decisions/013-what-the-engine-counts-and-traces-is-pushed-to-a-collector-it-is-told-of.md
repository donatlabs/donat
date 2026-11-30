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
(`name=value,…`, a value may be a secret reference read at start-up, ADR 012),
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

**One server span per HTTP request, a client span per SQL statement and per
outbound call made inside it.** The request span is named
`{method} {route template}` (it runs after routing, so `/api/rest/{*path}`,
never the path a caller typed) and carries the method, the route, the status,
and, for a data surface, the surface and the role. A query or mutation span
carries `db.system.name` and whether it was a query or a mutation. An upstream
MCP call, an action handler and a remote schema each get a client span with the
method, the host and the status. `/healthz` and `/readyz` are not traced: an
orchestrator probes them every few seconds on every replica. The parent is found through a task-local the
request middleware sets, so nothing threads a context through call sites. Code
that runs outside a request (cron, event delivery, Process workers, which
is where connector calls run) has no parent and records no span.

**A caller's W3C `traceparent` is continued**: its trace id and its span as
the parent. A caller that is not sampling (flag clear) is not sampled here
either. Anything that is not a valid `traceparent` starts a new trace.

**Labels and attributes are bounded the way ADR 011 bounds labels.** A span
never carries query text, variables, a token, a claim other than the role, a
raw path or query string, or a tool's arguments. The conformance case asserts
that none of these reach the collector.

**Nothing waits on telemetry.** Finished spans go to a bounded queue (4096);
a full queue drops and counts. One drainable loop
(`crate::shutdown::idle`, ADR 001) pushes the metrics and then the queued
spans in batches of 512 every interval. On a stop it waits until the listener
has answered its last requests, and pushes once more inside the drain's grace.
A failed push is a warning naming the signal and why (never a header value),
a count, and, for spans, a drop: it is not retried, because a collector that
is down would otherwise grow the engine's memory.

**The chart** adds `otlp.endpoint`, `otlp.headersSecret` (a Secret key holding
`DONAT_OTLP_HEADERS`), `otlp.serviceName` and `otlp.intervalSeconds`. It sets
the variables in every container, so the validate step checks what `serve`
will read. It refuses `env.DONAT_OTLP_*`, an endpoint that is not http(s) or
has a path, and headers without an endpoint (`scripts/check_helm_chart.py`).

## Alternatives

| Option | Why Not |
|--------|---------|
| The `opentelemetry` + `opentelemetry-otlp` crates and `tracing-opentelemetry` | The build cost ADR 011 declined, plus a second subscriber layer whose span fields would have to be audited for what a caller typed. Five metric families and one span shape do not need a client library. |
| OTLP/gRPC or protobuf over HTTP | Needs `tonic`/`prost` and generated code. JSON over HTTP is accepted by every intake named in the context. |
| Export `tracing` spans through a subscriber layer | Only one `tracing` span exists (the request's log span). A layer would turn every future log span into exported telemetry by default, and the role and status are known after the span opens. An explicit task-local context keeps what is exported a deliberate list. |
| Retry a failed push, or keep spans until the collector is back | Unbounded memory while a collector is down. A cumulative metric loses nothing by a missed push, and a dropped span is counted. |
| Propagate `traceparent` to upstreams and action handlers | Useful, but it changes what the engine sends to third parties. It is a later, separate decision. |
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
- Counts and spans are per process, as in ADR 011. The collector separates
  replicas by `service.instance.id`.
