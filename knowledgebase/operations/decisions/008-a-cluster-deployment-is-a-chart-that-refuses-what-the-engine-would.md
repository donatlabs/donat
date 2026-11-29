---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[operations]]"
---

# A cluster deployment is a chart that refuses what the engine would

> **Note, 2026-11-29.** The three engine gaps under Consequences — refusals
> about sessions that only `serve` made, shutdown defaults that met
> Kubernetes' grace exactly, and no way to migrate a second source — are closed
> by [[009-the-gate-runs-serves-own-checks-and-a-stop-fits-the-default-grace]].
> The chart's shutdown defaults are now 5 + 15, and `migrations.extraSources`
> migrates further sources.

## Context

The engine shipped as an image and a compose file. A platform team expects
`helm install` and a Terraform module, and writes its own when there is none.
A hand-written manifest gets the things this directory's decisions are about
wrong in quiet ways: both probes on `/healthz`, which [[003-a-replica-announces-its-own-readiness]]
calls the one way to hold it wrong; Kubernetes' default 30-second grace
against an engine whose defaults wait 5 + 25 seconds, so `SIGKILL` races the
end of the drain [[001-bounded-and-drainable-by-default]] exists for;
`donat validate` skipped, or run against the schema before `migrate` has
finished; a credential in a values file. Each of these runs, and is wrong.

A chart also has a problem a compose file does not. Helm runs a
pre-install hook before the release's ordinary resources exist, so a
migration Job cannot mount a ConfigMap the same release creates, nor run as a
ServiceAccount it creates.

## Decision

`deploy/helm/donat` runs one Deployment of `donat serve` and a pre-install /
pre-upgrade Job. The Job applies the engine's own migrations, then the
application's, then the Process revisions and event-trigger DDL, then runs
`donat validate` with the engine's full environment. A failed gate stops the
release before any replica is replaced. Validating in an init container
instead is available. The Job is the default because a refused init container
leaves a rollout stuck halfway, while a refused hook leaves the old release
serving. The Job never receives `DONAT_METADATA_DIR`: `donat migrate` reads
it and would check the metadata against a schema it has not finished
applying.

Metadata and application migrations come from values (a ConfigMap), from a
ConfigMap the operator manages, or from the operator's own image. When the
Job is a hook, the chart renders a hook-scoped copy of each ConfigMap it
creates, weighted before the Job and deleted once the hooks succeed. The Job
uses the `default` ServiceAccount unless one is named. Neither pod mounts an
API token.

The templates refuse, at render time, what the engine would refuse at boot
or get wrong without complaint:

- a chart-owned name in `env`, or one that ends like a credential;
- a readiness probe that is not an `httpGet` on `/readyz`, and a liveness
  probe on it;
- a grace period that does not exceed delay + grace;
- `login.enabled` without an origin;
- an origin whose scheme the chart cannot know. A host absent from
  `ingress.tls` might sit behind TLS ended at a load balancer, and a guessed
  `http` would issue sessions in the wrong name and drop the cookies'
  `Secure` flag;
- two different origins named for one engine, following
  [[006-configuration-names-a-fact-once-and-refuses-to-choose]];
- an `extends.yaml` in ConfigMap-delivered metadata.

CI renders the chart with every option on, validates the output against the
Kubernetes schemas, and asserts that each refusal still refuses.

The chart's `appVersion` is the engine release it installs by default, and
the release workflow refuses to tag a version it does not match. The chart
needs the engine's own login, and a chart defaulting to an older image would
set variables that image ignores and validate metadata against tables it
never created.

`deploy/terraform/donat` installs the chart with one `helm_release` and
configures no provider. It reads a local metadata directory into the chart's
`files` and leaves out `*_test.yaml`, and its plan-only tests run against a
mocked provider.

The structure is adapted from an MIT-licensed chart; provenance is in
[[declarative-saas/reference-porting-register]] (PORT-2026-023…029).

## Alternatives

| Option | Why Not |
|--------|---------|
| Validate only in an init container | A refusal leaves new pods crash-looping beside old ones mid-rollout; the hook refuses before anything is replaced. |
| Mount the release's own ConfigMap in the hook Job | It does not exist yet on first install; the hook pod is rejected. |
| Make the metadata ConfigMap itself a hook resource, kept after the hook | `helm uninstall` would leave it behind, and the engine's copy would not be part of the release. |
| Accept secrets in values and render a Secret | Puts credentials in the release record, in Terraform state and in every values file that is ever committed. |
| A ServiceMonitor, as the reference chart has | Added with the engine's `/metrics` endpoint ([[operations/decisions/011-what-the-engine-counts-is-served-on-a-port-of-its-own]]), off by default. |
| Derive `DONAT_AUTH_PUBLIC_URL` from the ingress whenever one is set | The engine refuses to boot with that variable and no session key, which lives in a Secret the chart cannot read; `login.enabled` says the key is there. |

## Consequences

`helm install` and `terraform apply` give a deployment that drains, gates on
`validate`, and holds no credential. A wrong combination fails `helm template`
with a sentence naming the value, before anything reaches a cluster.

The gate is only as wide as `donat validate`. Some refusals happen only at
`serve`: the login configuration (`DONAT_AUTH_*` against the session key),
an unusable `DONAT_GRAPHQL_JWT_SECRET`, one key used both to sign sessions
and to verify outside tokens, and no way to resolve a session. The Job does
not see them. They surface as new pods that never become ready while the old
ones keep serving. Widening `validate` to read them is engine work and
outside this change.

What we pay: values-delivered metadata is bounded by a ConfigMap's and a Helm
release record's 1 MiB each, and a ConfigMap carries only its own files. So a
large application, or one that `extends:` another, bakes its metadata into an
image. The two renderings of each ConfigMap are a second copy to keep
correct, and CI checks both. Without a metrics endpoint, the chart has no
autoscaling signal besides CPU and memory.
