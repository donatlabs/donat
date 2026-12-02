# donat Helm chart

Runs the donat engine on Kubernetes: one Deployment of `donat serve`, and a
Job that migrates and validates before every install and upgrade. The
Terraform module in [`deploy/terraform/donat`](../../terraform/donat) installs
this chart with the same inputs.

What a release does, in order:

1. **Migrate** (pre-install / pre-upgrade hook Job): the engine's own `donat.*`
   schema from the image, then the application's SQL migrations (and those of
   any further Postgres source, in its own database), then the Process
   revisions and event-trigger DDL the metadata implies.
2. **Validate** (`donat validate`, last step of that Job by default): the
   metadata against the schema as it now is, every credential the metadata
   names resolved from the environment, and everything `serve` would refuse
   at start-up about how sessions are resolved. A failure stops the release
   before any running replica is replaced.
3. **Serve**: the Deployment reads the metadata at boot and runs no DDL.

There is no admin role, no admin secret and no management API, so the chart
has none of them to configure. A role comes from a verified token, an
authentication hook or the engine's own login, and nothing in the chart grants
one.

## Before installing: one Secret

Credentials are referenced by name and never placed in values. Create a
Secret whose keys are the engine's environment variables:

```sh
kubectl create secret generic donat \
  --from-literal=DONAT_DATABASE_URL='postgresql://donat:…@db:5432/donat?sslmode=require' \
  --from-literal=DONAT_AUTH_SESSION_KEY="$(openssl rand -base64 48)"
```

Put in it whatever this deployment uses: `DONAT_GRAPHQL_JWT_SECRET`,
`DONAT_CREDENTIAL_KEY`, `DONAT_FILE_SIGNING_SECRET`, `DONAT_S3_KEY` /
`DONAT_S3_SECRET`, `DONAT_SSO_*_CLIENT_SECRET`, and every variable a
`value_from_env:` in the metadata names. A key that is missing fails
`donat validate` with the variable named. A credential that already lives
under another key of another Secret is wired one by one with `secrets.env`.

The engine refuses to boot unless it can resolve a session: a JWT
configuration, an authentication hook, the engine's own login, or
`DONAT_GRAPHQL_UNAUTHORIZED_ROLE` for public reads.

## Install

```sh
helm upgrade --install donat deploy/helm/donat -f my-values.yaml --timeout 20m
helm test donat        # the Service answers /readyz with 200
```

Helm waits on the migration hook for `--timeout`, which defaults to five
minutes. The Job's own budget (`migrations.activeDeadlineSeconds`) is fifteen.
With the default timeout, Helm reports a slow migration as failed while the
Job is still applying DDL.

The chart's `appVersion` is the engine release it ships with, and the
release workflow refuses to tag a version that does not match it. It is
0.10.0, the first release after the engine's own login (`donat.auth_user`)
landed; v0.9.0 does not have it. Until 0.10.0 is published, set `image.tag`
to an image built from this repository
(`docker build -t <registry>/donat:<tag> .`).

## Verifying the image

Every released image (`ghcr.io/donatlabs/donat` and its Docker Hub mirror
`docker.io/partyproject/donat`) is signed keylessly with cosign by this
repository's release workflow (`.github/workflows/release.yml`) at a version
tag. Nobody holds a signing key: the signature's certificate names the
workflow and the tag, GitHub's OIDC issuer vouches for it, and the public
Sigstore transparency log records it. Each image also carries SLSA build
provenance and signed SPDX SBOM attestations. There is one SBOM per platform
for the image's operating-system packages, and one each for the engine's
`Cargo.lock` and the panel's `package-lock.json`. The binary and the built
panel list none of their dependencies, so a scan of the image alone finds
only the Debian packages. The lockfile SBOMs are supersets of what ships:
they include development and build-only dependencies. Releases from 0.10.0
on are signed. Earlier images are not.

With cosign 3, before installing a version:

```sh
cosign verify ghcr.io/donatlabs/donat:0.10.0 \
  --certificate-identity-regexp '^https://github\.com/donatlabs/donat/\.github/workflows/release\.yml@refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$' \
  --certificate-oidc-issuer-regexp '^https://token\.actions\.githubusercontent\.com$'
```

The output names the digest that was verified. Put it in `image.digest`,
and the chart renders `repository:tag@digest`, so the cluster pulls the
bytes you checked and not whatever the tag points at later:

```yaml
image:
  tag: "0.10.0"
  digest: "sha256:…"   # from `cosign verify`, or the release notes
```

The SBOM and the provenance verify the same way:

```sh
cosign verify-attestation ghcr.io/donatlabs/donat:0.10.0 --type spdxjson \
  --certificate-identity-regexp '^https://github\.com/donatlabs/donat/\.github/workflows/release\.yml@refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$' \
  --certificate-oidc-issuer-regexp '^https://token\.actions\.githubusercontent\.com$'

gh attestation verify oci://ghcr.io/donatlabs/donat:0.10.0 --repo donatlabs/donat \
  --cert-identity-regex '^https://github\.com/donatlabs/donat/\.github/workflows/release\.yml@refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$'
```

`verify-attestation` prints every SBOM it verified. The same SBOMs are files
on each GitHub release (`donat-<version>-image-linux-<arch>.spdx.json`,
`donat-<version>-cargo.spdx.json`, `donat-<version>-panel-npm.spdx.json`).
An admission controller (Sigstore
policy-controller, Kyverno) can enforce the same identity and issuer at pull
time. The chart installs none.

The identity is anchored on purpose. An image the workflow published from a
manual run on a branch (a `latest` with no release behind it) is signed
`…/release.yml@refs/heads/<branch>`, and the command above refuses it.

## Metadata and migrations

Both come from one of three places (`metadata.source`,
`migrations.application.source`):

| Source | What it means |
|---|---|
| `none` | No metadata (the engine serves nothing of an application's), or no application migrations. |
| `configMap` | Rendered from `files` (path to content), or a ConfigMap you manage (`existingConfigMap`). |
| `image` | Baked into your own image at `path`. |
| `bundle` | One archive (`metadata/`, and `migrations/` with `migrations.application.source: bundle`), fetched by an init container before anything reads it, verified against `metadata.bundle.digest`, unpacked into an emptyDir at `/etc/donat/bundle`. For a release somebody else builds: pinned by digest, changed only by rolling the pods. |

**From values.** Nested paths keep their directories, so `!include` resolves
as it does on disk:

```yaml
metadata:
  source: configMap
  files:
    version.yaml: |
      version: 3
    databases/databases.yaml: |
      - name: default
        kind: postgres
        configuration:
          connection_info:
            database_url:
              from_env: DONAT_DATABASE_URL
        tables: "!include default/tables/tables.yaml"
migrations:
  application:
    source: configMap
    files:
      V20261129000000__note.sql: |
        create table public.note (id uuid primary key, body text not null);
```

From a checkout, per file:
`--set-file 'metadata.files.databases/databases\.yaml=metadata/databases/databases.yaml'`.
The Terraform module reads a whole directory for you. A ConfigMap holds at
most 1 MiB, and so does the Helm release record that carries these values.
A ConfigMap carries only its own files. Metadata that `extends:` another
directory, or `!include`s a file outside its own, needs image mode. The chart
refuses an `extends.yaml` in `files`.

**Baked into an image**, which versions the engine, the schema and the
metadata together and has no size limit:

```dockerfile
FROM ghcr.io/donatlabs/donat:0.9.0
COPY metadata/   /srv/app/metadata/
COPY migrations/ /srv/app/migrations/
```

```yaml
image:
  repository: registry.example.com/my-app
  tag: "2026.11.29"
metadata:
  source: image
  path: /srv/app/metadata
migrations:
  application:
    source: image
    path: /srv/app/migrations
```

A metadata or migration change in values rolls the replicas, because the
engine reads both at boot only; in image mode the new tag does that.

With several Postgres sources, list them in `metadata.sources`. Each one gets
its Process revisions deployed and its own `validate`. The engine's and the
application's SQL migrations go to `DONAT_DATABASE_URL`. Each further source
whose schema the Job should apply is listed in `migrations.extraSources`:

```yaml
metadata:
  source: image
  sources: [default, billing]
migrations:
  extraSources:
    - name: billing
      path: /srv/app/migrations-billing   # in your image; omit for the engine's schema only
```

The Job runs `donat migrate --schema-only --source billing` with the engine's
migrations and then with `path`. The engine finds the database from the
source's `connection_info` in the metadata, as `validate` does (an unset
`from_env` variable is refused, never replaced by the default database), so the
variable its `from_env` names belongs in the Secret. An entry without a name,
a name twice, a relative path, a name missing from `metadata.sources`, or a
list with no metadata to resolve it against is refused at render time.

## Configuration kept in the database

With `configuration.fromDatabase: true` the deployment's configuration lives
in its own database (ADR platform/010). Its editors change it from the panel
(Settings → Configuration) or through the `config_*` MCP tools, and each
published release is applied without a `helm upgrade`:

```sh
helm upgrade --install shop deploy/helm/donat \
  --set configuration.fromDatabase=true \
  --set configuration.firstEditor=owner
```

- The migration Job creates the first release. With `metadata.source: none`
  that is an empty one (`donat config init`) naming `firstEditor` as the
  role that edits. With `configMap` or `bundle` the metadata is imported as
  the first release (`donat config import --first-only`). The import happens only while
  no release is current: after that the editors own the configuration, and
  an upgrade never brings the seed back.
- The engine reads the current release (`DONAT_CONFIG_SOURCE=database`) and
  is never given the metadata directory as well.
- `<fullname>-applier` is a one-replica Deployment running `donat apply` with
  the engine's environment. It checks each published release, makes the
  schema changes the release declares, and makes the release current; the
  engine pods follow it without restarting.
- A release that changes what the engine builds at start-up (connectors,
  `mcp.yaml` upstreams, storage, processes, cron and event triggers) is
  served by the engine pods starting again, one at a time: a pod stops,
  drained, with exit code 75, only while another pod is ready (or when it is
  the only one), and Kubernetes restarts its container. Before stopping, a
  pod checks that it could start on the release; if it could not, it keeps
  serving the one before and says why on the release. With one replica the
  restart is a short gap; run two for none.
- Secrets the editors keep are sealed with `DONAT_CREDENTIAL_KEY`, which must
  then be in the Secret.
- A release's data changes (`data/*.sql`) run over
  `DONAT_DATA_CHANGE_DATABASE_URL`, which must be in the Secret: a login
  role with rights on the application's tables and no `USAGE` on the
  `donat_config` schema. For example, as the database owner:
  `CREATE ROLE app_data_change LOGIN PASSWORD '…'; GRANT USAGE ON SCHEMA public TO app_data_change; GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO app_data_change; ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO app_data_change;`
  The role may not create anything in any schema, use the `donat` or
  `donat_config` schemas, or be (or belong to) a superuser or a
  `pg_*_server_*` role; the applier checks, and refuses a release whose data
  changes would run as one. Without it, a release that carries data changes
  is refused.

## The engine's own login

Set `login.enabled: true` when the Secret holds `DONAT_AUTH_SESSION_KEY`. The
chart then sets `DONAT_AUTH_PUBLIC_URL`, the origin a browser uses. That is
`login.publicUrl` if set, or else `https://<host>` for a single ingress host
listed under `ingress.tls`. When TLS ends in front of the ingress, at a cloud
load balancer for instance, the chart cannot know the scheme and asks for
`login.publicUrl`. Guessing `http` would issue sessions in the wrong name and
drop the cookies' `Secure` flag without an error. A URL naming a different
host from the ingress, or `http` for a host the ingress serves over TLS, is
refused.

The engine refuses to boot with the URL and no key, and with the key and no
URL, so the switch has to match the Secret. `donat validate` reads the login
configuration through the same code `serve` does, so a mismatch fails the
Job, and the old release goes on serving, instead of showing up as new pods
that never become ready. The same holds for the engine's other refusals about
sessions: an unusable `DONAT_GRAPHQL_JWT_SECRET`, one key used both to sign
sessions and to verify outside tokens, and no way at all to resolve a session.

The first person is created from where the database already is, never over
HTTP:

```sh
kubectl exec -it deploy/donat -- donat auth invite --email you@example.com --role operator
```

## Stopping and probes

On `SIGTERM` the engine answers `/readyz` with `503 DRAINING` and keeps
serving for `shutdown.readinessDelaySeconds` (default 5), then stops accepting
and drains in-flight requests and worker items for up to
`shutdown.graceSeconds` (default 15), one deadline for both. The chart sets
`terminationGracePeriodSeconds` to delay + grace + 10 (30 with the defaults)
so the drain finishes before `SIGKILL`, and refuses a value that does not
exceed delay + grace. The defaults are the engine's own, so a manifest written
by hand without a grace period also stops inside Kubernetes' default 30 s.

Readiness is `/readyz`, liveness and startup are `/healthz`. Neither probes
the database, so a database blip neither empties the rotation nor
restart-loops the replicas. At render time the chart refuses a readiness
probe that is not an `httpGet` on `/readyz`, and a liveness probe on
`/readyz`.

## Hardening

The pod runs as uid 10001 with a read-only root filesystem, no privilege
escalation, every capability dropped and the `RuntimeDefault` seccomp profile.
`/tmp` is a small `emptyDir`. Neither the engine nor the Job mounts a
ServiceAccount token: none of them calls the Kubernetes API.

## Scaling

Replicas are safe side by side: cron, event delivery, file collection and
Process transitions claim their rows with `FOR UPDATE SKIP LOCKED`.
`autoscaling` adds a CPU/memory HorizontalPodAutoscaler and
`podDisruptionBudget` a budget (`maxUnavailable: 1` when neither bound is
given).

`metrics.enabled` serves what the engine counts — calls by surface, role and
outcome, their duration, MCP tool calls — on a port of its own
(`metrics.port`, never 8080, never through the Ingress), and
`metrics.serviceMonitor.enabled` adds a Prometheus Operator ServiceMonitor for
it. Datadog and an OpenTelemetry Collector scrape the same endpoint. Logs are
structured (`logFormat: json`) with the caller's `x-request-id` as a field.

`otlp.endpoint` (`http://otel-collector:4318`, no path) pushes the same counts
and a span per request — with a child per SQL statement and outbound call —
over OTLP/HTTP JSON to a collector: an OpenTelemetry Collector, a Datadog Agent
or Grafana Alloy. `otlp.headersSecret` names a Secret key holding
`name=value,name=value` headers for every push (an intake's API key). A
caller's `traceparent` is continued, and an MCP upstream, action handler or
remote schema called inside a traced request receives the `traceparent` of the
engine's call (`otlp.propagate: false` stops that header and keeps the spans);
a span never carries a query, a variable, a token or a raw path. An endpoint with a path, or not http(s), is refused at
render time, as the engine refuses it.

## Credentials from a secret store

Any credential's variable may hold a reference instead of the value. The
engine reads it once at start-up, before anything else.

- `vault://<mount>/<path>#<key>` (KV v2): signing in with `VAULT_TOKEN`,
  AppRole (`DONAT_VAULT_APPROLE_ROLE_ID`, `DONAT_VAULT_APPROLE_SECRET_ID`) or
  its Kubernetes service account (`DONAT_VAULT_KUBERNETES_ROLE`), at
  `VAULT_ADDR`.
- `awssm://<name-or-ARN>[#<key>]`: a Secrets Manager secret, whole or one key
  of its JSON. The engine signs as the AWS environment says: on EKS, annotate
  the service account (`serviceAccount.annotations:
  {eks.amazonaws.com/role-arn: …}`) and IRSA provides `AWS_ROLE_ARN` and
  `AWS_WEB_IDENTITY_TOKEN_FILE`; elsewhere `AWS_ACCESS_KEY_ID` and
  `AWS_SECRET_ACCESS_KEY`. The region is the ARN's or `AWS_REGION`. EKS Pod
  Identity and ECS task roles work through the container credentials they
  inject; instance profiles are not read yet.
- `azkv://<vault>/<secret>[#<key>]`: an Azure Key Vault secret, signed in as
  the application `AZURE_TENANT_ID` / `AZURE_CLIENT_ID` with
  `AZURE_CLIENT_SECRET`, or on AKS with workload identity
  (`AZURE_FEDERATED_TOKEN_FILE`, which the webhook injects). China and US
  Government are recognised from `AZURE_AUTHORITY_HOST`; any other cloud sets
  `DONAT_AZURE_KEYVAULT_SUFFIX`. Managed identity (IMDS) is not read yet.
- `gcpsm://projects/<p>/secrets/<s>[/versions/<v>][#<key>]`: a Google Secret
  Manager secret, as the service account of the metadata server (GKE workload
  identity, Compute Engine) or of the key file
  `GOOGLE_APPLICATION_CREDENTIALS` names.

A reference that cannot be read stops the pod — and the migration Job's
`donat validate` — naming the variable and never a value.

`secrets.refreshSeconds` (`DONAT_SECRETS_REFRESH_SECONDS`; 60 or more is
recommended) reads every reference again on that interval while the engine
runs. A credential the engine reads where it uses it — an MCP upstream's
header, an action's or a trigger's `value_from_env` header, a connector
instance's key, an inbound REST endpoint's secret, an OTLP header whose own
value in `DONAT_OTLP_HEADERS` is a reference — reaches the next call with no
restart. A store that fails keeps the last value read, logs the variable and
counts in `donat_secret_refresh_failures_total{variable}`; a change counts in
`donat_secret_rotations_total{variable}`. What the engine reads once — a
database URL, `DONAT_AUTH_SESSION_KEY`, `DONAT_CREDENTIAL_KEY`,
`DONAT_GRAPHQL_JWT_SECRET`, TLS material, an OAuth2 client's identity, a
whole `DONAT_OTLP_HEADERS` that is one reference — still takes a rolling
restart, and the start-up log names each such reference.

## Values

| Value | Default | Meaning |
|---|---|---|
| `image.repository` / `tag` / `digest` / `pullPolicy` | `ghcr.io/donatlabs/donat` / appVersion / `""` / `IfNotPresent` | The image every container runs; a digest pins the bytes. |
| `imagePullSecrets` | `[]` | |
| `secrets.existingSecret` | `donat` | Secret whose every key becomes an environment variable. Needs `DONAT_DATABASE_URL`. |
| `secrets.extraSecrets` | `[]` | More Secrets wired the same way. |
| `secrets.env` | `{}` | `NAME: {secretName, key}` for single variables from other Secrets. |
| `secrets.refreshSeconds` | `null` | `DONAT_SECRETS_REFRESH_SECONDS`: read secret references again every that many seconds (1 or more; 60 or more recommended). Unset: at start-up only. |
| `env` | `{}` | Plain, non-secret `DONAT_*` settings. Names ending like a credential (…SECRET, …PASSWORD, …TOKEN, …_KEY, …DATABASE_URL) and chart-owned names are refused; `DONAT_AUTH_PASSWORD` is allowed. |
| `envConfigMaps` | `[]` | ConfigMaps of non-secret settings, as environment. |
| `logFormat` | `json` | `DONAT_LOG_FORMAT`: `json` or `text`. |
| `login.enabled` | `false` | The Secret holds `DONAT_AUTH_SESSION_KEY`; set `DONAT_AUTH_PUBLIC_URL`. |
| `login.publicUrl` | `""` | The browser origin. When empty: `https://<host>` for a single ingress host listed under `ingress.tls`, refused otherwise. |
| `metadata.source` | `none` | `none`, `configMap`, `image` or `bundle`. |
| `metadata.bundle.url` / `urlSecretKeyRef` | `""` | `bundle`: where the archive is; a presigned URL goes through a Secret. Exactly one. |
| `metadata.bundle.digest` | `""` | `bundle`: `sha256:<64 hex>` of the archive. Required. |
| `metadata.bundle.image` / `sizeLimit` | `alpine:3.20@sha256:…` / `64Mi` | `bundle`: what fetches and unpacks, and how big the emptyDir may grow. |
| `networkPolicy.enabled` | `false` | A default-deny NetworkPolicy for the release's pods: `ingress.from` peers, `egress.rules`, DNS, and the Internet less private ranges and `egress.internet.except`. |
| `resourceQuota.enabled` / `hard` | `false` / `{}` | A ResourceQuota for the namespace, `hard` as written. |
| `limitRange.enabled` / `limits` | `false` / `[]` | A LimitRange for the namespace, `limits` as written. |
| `metadata.path` | `/etc/donat/metadata` | Where the engine reads it (in your image, for `image`). |
| `metadata.files` | `{}` | `configMap`: relative path to content. |
| `metadata.existingConfigMap` / `existingConfigMapItems` | `""` / `[]` | `configMap`: a ConfigMap you manage, and where each key lands. |
| `metadata.sources` | `[]` | Sources to deploy and validate; empty means the only Postgres source. |
| `migrations.enabled` | `true` | Render the migration Job. |
| `migrations.engineDir` | `/usr/share/donat/migrations` | The engine's own migrations, in the image. |
| `migrations.application.source` / `path` / `files` / `existingConfigMap` | `none` / `/etc/donat/migrations` / `{}` / `""` | The application's SQL migrations, as for metadata (a flat directory). |
| `migrations.extraSources` | `[]` | Further Postgres sources (`name`, optional absolute `path`) whose schema the Job applies to their own database; each also listed in `metadata.sources`. |
| `migrations.processRevisions` | `true` | Deploy Process revisions and event-trigger DDL after the schema. |
| `migrations.hooks.helm.enabled` / `weight` | `true` / `"0"` | Run the Job as a Helm pre-install / pre-upgrade hook; its ConfigMaps take `weight` - 1. With no hook, the Job name carries a hash of what it runs. |
| `migrations.hooks.argocd.enabled` | `false` | Run it as an Argo CD PreSync hook. |
| `migrations.backoffLimit` / `activeDeadlineSeconds` / `ttlSecondsAfterFinished` | `2` / `900` / `600` | Retries, the wall-clock budget across them (give `helm` a longer `--timeout`), cleanup. |
| `migrations.serviceAccountName` | `""` | The Job's account; `default` while the chart creates the engine's. |
| `migrations.resources`, `podAnnotations`, `podLabels`, `jobAnnotations`, `nodeSelector`, `tolerations`, `affinity` | | The Job pod. `resources` also sizes the validate init container. |
| `validate.where` | `job` | `job`, `initContainer`, `both` or `none`. `job` needs `migrations.enabled`. |
| `database.sslRootCert.secretName` / `configMapName` / `key` | `""` / `""` / `ca.crt` | A private CA bundle for `verify-ca` / `verify-full`; replaces the host trust store. |
| `panel.enabled` | `true` | Serve the platform panel from the image on the same origin. |
| `replicaCount` | `2` | When autoscaling is off. |
| `extraArgs` | `[]` | Arguments after `donat serve`. |
| `shutdown.readinessDelaySeconds` / `graceSeconds` | `5` / `15` | The two-phase stop. |
| `shutdown.terminationGracePeriodSeconds` | delay + grace + 10 | Must exceed delay + grace. |
| `readinessProbe` / `livenessProbe` / `startupProbe` | `/readyz` / `/healthz` / `/healthz` | |
| `resources` | 100m / 128Mi requested, 512Mi limit | |
| `podSecurityContext` / `securityContext` | non-root, read-only root, no capabilities | |
| `tmpSizeLimit` | `64Mi` | The `/tmp` emptyDir. |
| `serviceAccount.create` / `name` / `annotations` / `automount` | `true` / `""` / `{}` / `false` | |
| `podAnnotations`, `podLabels`, `deploymentAnnotations`, `strategy`, `minReadySeconds`, `priorityClassName` | | `podLabels` cannot set a selector label. |
| `nodeSelector`, `tolerations`, `affinity`, `topologySpreadConstraints` | | |
| `extraVolumes`, `extraVolumeMounts`, `extraInitContainers`, `extraContainers` | `[]` | |
| `service.type` / `port` / `annotations` | `ClusterIP` / `8080` / `{}` | |
| `autoscaling.enabled` / `minReplicas` / `maxReplicas` / `targetCPUUtilizationPercentage` / `targetMemoryUtilizationPercentage` / `behavior` | `false` / `2` / `10` / `75` / `null` / `{}` | |
| `podDisruptionBudget.enabled` / `minAvailable` / `maxUnavailable` | `false` / `null` / `null` | |
| `ingress.enabled` / `className` / `annotations` / `hosts` / `tls` | `false` / `""` / `{}` / `[]` / `[]` | Every path of every host to the one Service. |
| `extraResources` | `[]` | Extra manifests, templated against the release. |

`values.schema.json` checks the shapes; the templates refuse the combinations
that are wrong in a way a schema cannot see.

## Checking a change to the chart

```sh
helm lint deploy/helm/donat
helm lint deploy/helm/donat -f deploy/helm/donat/ci/full-values.yaml
helm template t deploy/helm/donat -f deploy/helm/donat/ci/full-values.yaml | kubeconform -strict -summary
```

CI runs the same, plus the refusals above, in `.github/workflows/deploy.yml`.

Parts of this chart are adapted from third-party material; see
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
