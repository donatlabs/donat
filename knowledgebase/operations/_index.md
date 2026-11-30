# Operations — deploying and running the engine

> How the engine behaves as a process rather than as a compiler: what bounds a
> request, how it connects to its database, how it stops, and what an operator
> can see and do without a permission bypass.

**Status: in progress (August 2026).** The decisions here came out of an audit
of the engine as a deployed product rather than as a library, and they mostly
close gaps between the internal-component threat model recorded in
[[security-audit]] (June 2026) and the public image the README now documents.

## Decisions

- [[decisions/001-bounded-and-drainable-by-default]] — a statement ceiling on
  every pooled session, a deadline on every request-response surface (but not
  on websocket upgrades), a panic that becomes a response, and a `SIGTERM`
  that drains the HTTP server and every background worker instead of cutting
  them off
- [[decisions/002-the-engine-speaks-tls-to-postgres]] — one shared TLS
  connector replaces the hard-coded `NoTls` at every connection site, and an
  unusable `DONAT_GRAPHQL_JWT_SECRET` stops the boot instead of silently
  disabling token verification
- [[decisions/003-a-replica-announces-its-own-readiness]] — stopping happens in
  two phases, so a balancer is told before it is true; `/readyz` reports the
  first phase and neither probe touches the database
- [[decisions/004-the-other-end-of-a-socket-is-not-trusted-to-behave]] — every
  upstream response is read against a ceiling and abandoned past it, and a
  pooled connection is proved alive before it is handed out
- [[decisions/005-the-deploy-gate-and-the-log-are-for-the-operator]] —
  `validate` resolves the credentials `serve` will need, and
  `DONAT_LOG_FORMAT=json` gives a collector something to read
- [[decisions/008-a-cluster-deployment-is-a-chart-that-refuses-what-the-engine-would]]
- [[decisions/011-what-the-engine-counts-is-served-on-a-port-of-its-own]]
  — `deploy/helm/donat` and `deploy/terraform/donat`: a pre-upgrade Job that
  migrates and validates before any replica is replaced, probes and grace
  period matched to the two-phase stop, credentials only by Secret reference,
  and render-time refusals for the combinations the engine would refuse or
  get quietly wrong
- [[decisions/009-the-gate-runs-serves-own-checks-and-a-stop-fits-the-default-grace]]
  — `validate` refuses what `serve` refuses about sessions through the same
  function, a stop is bounded by delay + grace (5 + 15 by default, inside
  Kubernetes' 30 s), and `migrate --schema-only --source` applies a second
  Postgres source's schema to its own database
- [[decisions/010-a-released-image-is-signed-by-the-workflow-that-built-it]]
  — keyless cosign signatures over each published digest, signed SPDX SBOMs
  (image packages and the lockfiles it is built from), SLSA provenance, a
  documented `cosign verify` the release smoke runs, and a CI check that
  refuses an image pushed without them

- [[decisions/013-what-the-engine-counts-and-traces-is-pushed-to-a-collector-it-is-told-of]]
  — `DONAT_OTLP_ENDPOINT` pushes the `/metrics` families and a span per
  request (children per SQL statement and outbound call) over OTLP/HTTP JSON;
  a caller's `traceparent` is continued, a span carries no query, token or
  raw path, and a collector that is down fails no request

- [[decisions/014-a-secret-reference-may-be-read-again-and-a-credential-is-read-where-it-is-used]]
  — `DONAT_SECRETS_REFRESH_SECONDS` reads every secret reference again in a
  drainable loop; a credential read where it is used takes the value last
  read (connector instances are compiled again), a failing store keeps the
  last good value, both counted by variable; what is consumed at start-up
  still takes a restart

## Related

- [[decisions/012-a-credential-may-be-a-reference-read-from-a-secret-store-at-start-up]]
  — `vault://mount/path#key` in any credential's variable is read from Vault
  (token, AppRole or Kubernetes) before anything reads the environment;
  amended by 014
- [[declarative-saas/decisions/002-durable-process-operational-contracts]] —
  owns the operator contract for durable Processes: the drain requirement the
  shutdown work implements, and the two read-only CLI diagnostics
  (`donat process inspect`, `donat process verify-history`) that are the only
  permitted operator entry points
- [[security-audit]] — the ranked security findings and their resolution
