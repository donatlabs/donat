---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[operations]]"
---

# The gate runs `serve`'s own checks, a stop fits the default grace, and every source is migrated

## Context

Writing the Helm chart ([[008-a-cluster-deployment-is-a-chart-that-refuses-what-the-engine-would]])
put the engine's deploy-time commands in front of an orchestrator, and three
gaps showed.

**`validate` passed what `serve` refused.** [[005-the-deploy-gate-and-the-log-are-for-the-operator]]
taught `validate` to resolve the credentials the metadata names, but how a
session is resolved was read only by `serve`, inline in `main`: the login
settings against `DONAT_AUTH_SESSION_KEY`, the parse of
`DONAT_GRAPHQL_JWT_SECRET`, the refusal of one key used both to sign the
engine's sessions and to verify an outside issuer's, and the refusal of a
deployment with no way to resolve a session at all. The chart's Job ran
`validate` with the engine's whole environment and passed. The new pods then
refused to start and never became ready, while the old ones kept serving the
previous release. Nothing in the release said why.

**The shutdown defaults added up to Kubernetes' default grace exactly.** A
5-second readiness delay plus a 25-second drain is 30 seconds, which is the
`terminationGracePeriodSeconds` a manifest gets when it sets none. The
orchestrator's clock starts before the engine's: it decides to stop the pod,
runs any `preStop` hook, then delivers the signal. So a bare manifest raced
`SIGKILL` on every stop. The 25 seconds was also not the bound it looked like.
`main` waited for the HTTP server to finish its requests with no deadline, and
only then started the workers' 25 seconds. A request still running when the
listener closed (the request deadline is 60 seconds) pushed the whole stop past
any grace period.

**`migrate` applied SQL only to the default database.** `donat migrate
--migrations-dir` wrote to `DONAT_DATABASE_URL`. With `--metadata-dir` and
`--source` it reached another source's database, but it also checked that
source's metadata and reconciled its Process revisions and event triggers, in
the same step. A second source's application schema therefore had to exist
before the only command that could apply it would run. It was applied by hand.

## Decision

**One function resolves sessions, and both commands call it.**
`donat_server::session_resolution::SessionResolution::from_env` holds every
start-up refusal about sessions, in the order `serve` always refused them:
retired login variables, the login configuration, the JWT configuration, the
shared key, and having no way in. `refusal_for(&metadata)` holds the checks
that need the metadata too: a tenant no `claims_map` can carry, and an
unauthorized role that may store a query or take part in an approval. `serve`
stops on the first error. `validate` reports it as a problem prefixed `serve
would refuse to start`, beside the metadata's own problems, and exits
non-zero. Neither command has its own copy of these checks. The conformance
cases run each environment refusal through both commands and check that both
say it in the same words, and run the stored-query refusal through
`validate` beside the existing case that runs it through `serve`.

The engine's own login now counts as a way in, as it always did in `serve`,
and the message for "no session can be resolved" names it.

`validate --embedded` skips these checks for metadata that a program
embedding the engine serves. Such a program hands the core each session itself
and reads none of these variables. Serve's other start-up refusals, such as a
handler-less action, already apply only to `serve` for the same reason.

**A stop takes at most the delay plus the grace, and the defaults leave
headroom.** `DONAT_SHUTDOWN_GRACE_SECONDS` now defaults to 15. Once the
listener closes, the requests in flight and the background workers drain
together against one deadline (`shutdown::drain`), and then the process exits
whatever is left. It exits explicitly rather than returning, because dropping
the runtime would wait without a bound for blocking tasks still running, such
as a SQLite query or a password hash. So the longest stop is delay + grace, 20 seconds by default.
That leaves 10 seconds of Kubernetes' default 30 for the hook, the signal and
the exit. A unit test holds the defaults to that headroom, and two paused-clock
tests check that a slow request cannot stretch the bound. The chart's defaults
match the engine's, so its derived `terminationGracePeriodSeconds` (delay +
grace + 10) is 30.

**`migrate --schema-only` applies SQL and nothing else, to the selected
source.** With a metadata directory and `--source`, the source's database is
resolved from its `connection_info` with the resolver `validate` uses. An unset
`from_env` variable is refused by name rather than falling back to the default
database. Then the migrations are applied, and no metadata is checked or
reconciled. Without the flag every existing form behaves as before. The chart
takes `migrations.extraSources` (a name and an optional absolute path) and
runs `--schema-only` for each source, first with the engine's migrations and
then with the source's own. This happens after the default database's schema
and before the per-source Process revisions and `validate`. The chart refuses
an entry with no name, a name given twice, a relative path, a name missing from
`metadata.sources`, and the list when there is no metadata or no Job.

## Alternatives

| Option | Why Not |
|--------|---------|
| Copy the session checks into `validate` | Two copies drift. The gap existed because the checks lived in one place that only `serve` reached. |
| Have `validate` run `serve` up to the listener and stop | That opens pools, starts nothing useful, and couples the gate to the order of the boot. The checks are pure functions of the environment and the metadata. |
| Check only the session settings that are present, and skip "no way in" | A deployment with no way in is the refusal most likely to reach a cluster, because nothing is misspelled. It is just missing. |
| Detect an embedded deployment from handler-less actions | That guesses. Embedded metadata may declare no action at all ([[006-configuration-names-a-fact-once-and-refuses-to-choose]]). |
| Keep 25 s and tell manifests to raise their grace period | The defaults are what a manifest that says nothing gets, and the chart is not the only manifest. |
| Shorten the readiness delay instead | A balancer polling every few seconds needs those seconds to see the replica go ([[003-a-replica-announces-its-own-readiness]]). Fifteen seconds of drain is still half the statement ceiling, and an item that needs more is one a stop cannot finish anyway. Its lease expires for another replica. |
| Keep waiting for requests without a deadline, and bound only the workers | A request that outlives the listener then decides how long a stop takes. |
| Let `migrate --source` apply SQL without a metadata directory | The source's database is only known from the metadata. A bare name would mean a second way to name a database. |
| Make `--metadata-dir --source` stop checking the metadata | It would change what every existing deployment step does. The check after the schema is what keeps a bad candidate from reaching the reconciliation. |
| Migrate every source in `metadata.sources` automatically in the chart | Each source needs its own directory of migrations, which the chart cannot infer, and a source without its own schema should not be given the default one. |

## Consequences

The deploy gate now covers sessions. A wrong login switch, an unusable JWT
configuration, a shared key or a deployment with no way in fails the Job, and
the old release keeps serving with the reason in the Job's log. In exchange,
`validate` needs the serving environment's session settings. A
`validate` run with only a database URL, as in some local scripts, CI steps
and the repository's own conformance cases, now refuses with "no session can be
resolved". Those callers pass what the engine gets. The compose examples share
one anchor between `validate` and the engine, and the conformance cases share
`VALIDATE_SESSION_ENV`. Metadata an embedding program serves uses `--embedded`,
as the lending example's CI does.

A stop is 10 seconds shorter by default. A worker item or request that needed
between 15 and 25 seconds to finish on a stop is now cut off. Its lease expires
or its caller sees a dropped connection, which the bound was always going to do
at some length. A deployment that wants the longer drain sets the variable and
a grace period to match. The chart refuses a grace period that does not cover
it.

A second Postgres source is migrated by the engine. The chart's Job needs the
variable that source's `from_env` names in its environment, as `serve` does,
and a source listed in `migrations.extraSources` must also be listed in
`metadata.sources`. The Terraform module passes it through `values`. It has no
input of its own yet.

One difference is left as it was. When a source's `from_env` variable is
unset, `serve` falls back to the default database URL, while `validate` and
`migrate` refuse. The gate and the migration therefore stop where `serve`
would quietly read the wrong database. Making `serve` refuse too is a change
to the boot of every deployment, so it is left for a decision of its own.
