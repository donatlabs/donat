---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[operations]]"
---

# What the engine counts is served on a port of its own

> Amended by [[operations/decisions/013-what-the-engine-counts-and-traces-is-pushed-to-a-collector-it-is-told-of]]:
> the same counts, and a span per request, are also pushed over OTLP/HTTP
> JSON when `DONAT_OTLP_ENDPOINT` names a collector.

## Context

The engine logged, and the call journal (API-surfaces ADR 025) keeps a row a
call for the people a deployment names. Neither is what a platform team's
monitoring reads. The Helm chart
([[operations/decisions/008-a-cluster-deployment-is-a-chart-that-refuses-what-the-engine-would]])
shipped no ServiceMonitor, and autoscaling could only use CPU and memory,
because there was nothing to scrape.

## Decision

The engine counts every call the journal sees, whether or not the deployment
keeps a journal (`crates/server/src/telemetry.rs`):

- `donat_requests_total{surface,role,status}`;
- `donat_failed_requests_total{surface,role,error_code}`;
- `donat_request_duration_seconds{surface}`, a histogram with buckets from
  5 ms to 120 s;
- `donat_mcp_tool_calls_total{tool,status}`;
- `donat_build_info{version}`.

The metric split and the buckets follow the reference recorded as
`PORT-2026-032`.

**Labels are bounded by what the deployment declares:** its surfaces, roles
and published tools, and the engine's error codes. They never carry a person,
a tenant or anything a caller typed. A tool the deployment does not have is
counted as `unknown`.

**The text is served on a port of its own**, `DONAT_METRICS_PORT` (off when
unset): `GET /metrics` and nothing else. It is never served beside the API,
so counts a deployment's operator reads are not handed to its callers. The
listener stops when the stop begins, like the API's.

**The chart** adds `metrics.enabled`, `metrics.port` (never 8080) and an
optional `metrics.serviceMonitor`. `scripts/check_helm_chart.py` holds the
refusals.

Datadog and an OpenTelemetry Collector scrape the same endpoint, so neither
needs its own exporter in the engine.

## Alternatives

- **`/metrics` on the API port:** hands call volumes per role to every caller,
  and needs an auth story the engine deliberately does not have for
  operator-only data.
- **The `prometheus` or `opentelemetry` crates:** a client library and an OTLP
  exporter for five metric families, at a build cost the workspace keeps
  small. The exposition format is plain text.
- **Per-tenant or per-person labels:** unbounded cardinality, and a person's
  activity in the operator's monitoring.

## Consequences

- Counts are per process. A scrape of each replica, summed by Prometheus, is
  the deployment's total.
- No traces yet. An OTLP trace exporter is a later decision, if a team asks
  for spans rather than counts. (Taken in
  [[operations/decisions/013-what-the-engine-counts-and-traces-is-pushed-to-a-collector-it-is-told-of]].)
