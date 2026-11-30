---
type: decision
status: proposed
date: 2026-11-30
features:
  - "[[platform]]"
  - "[[declarative-saas/decisions/097-a-tenant-is-a-compiler-layer-not-a-filter-somebody-remembered]]"
  - "[[operations/decisions/008-a-cluster-deployment-is-a-chart-that-refuses-what-the-engine-would]]"
---

# An organization is a deployment, and the engine does not know it is hosted

## Context

donat is also offered hosted: somebody signs up, gets an **organization**,
and an analyst with an agent declares that organization's application through
the service, with no checkout and no files of their own. Many organizations
share one service. The hosted service lives in a private repository,
[`donatlabs/cloud`](https://github.com/donatlabs/cloud); this decision records
the part of it that binds *this* repository.

Two words have to be kept apart, because the engine already owns one of them.

- A **tenant** ([[declarative-saas/decisions/097-a-tenant-is-a-compiler-layer-not-a-filter-somebody-remembered]])
  is a slice of rows inside *one* application: Pethub's stores share Petshop's
  schema, permissions and processes, and differ only in `tenant_id`.
- An **organization** is above that. Two organizations do not share a schema,
  a permission, a process, a login, a single sign-on provider or a version of
  the engine. An organization may itself be tenanted — one that runs a
  marketplace declares its own `tenancy.yaml` — and that is none of the
  service's business.

So the organization boundary is not a predicate. It is everything that,
inside one engine, is single: the metadata snapshot, the database and the
engine's own `donat` schema in it, `DONAT_AUTH_*` and `DONAT_SSO_*`, the
session signing key, the credential key, the background workers, the secret
references.

## Decision

**An organization is one deployment of the engine, exactly as a self-hosted
one is** — its own release of `deploy/helm/donat`, its own database, its own
users in its own `donat.auth_user`, its own keys. **Nothing in `crates/server`
names an organization, a cell, a plan or a release.** The engine is the stock
image at a pinned version; the service never forks or patches it. What an
organization serves reaches its engine the way it reaches any deployment: a
metadata directory and migrations at boot, replaced by a rollout through the
chart's own migrate-and-validate Job
([[operations/decisions/009-the-gate-runs-serves-own-checks-and-a-stop-fits-the-default-grace]]).
There is still no runtime configuration surface.

**The service itself is a donat application**, served by the same engine; the
only program beside it is a provisioner that does on infrastructure what an
operator does by hand with `donat`, `helm` and `psql`. If the service cannot
be declared, that is a gap in the engine, opened here with a failing
conformance case — the hosted service is the first customer of the format,
not an exception to it.

**The rule against an admin role holds one level up.** The service holds no
session for an organization's engine and no credential into its database;
infrastructure rights in a cell are deploy-time rights
([[api-surfaces/decisions/013-a-role-is-established-by-a-verified-token-or-a-hook-and-by-nothing-else]]).

### What the engine owes a host that does not trust its tenants' declarations

A self-hosted deployment trusts its own metadata. A host runs metadata,
migrations and tests written by a party it does not trust, and the engine
today lets a declaration reach what the pod was given. Each item below is an
engine change, made here with its own test, useful to any deployment that
serves metadata it did not write:

| Change | Why | Where it is proved |
|---|---|---|
| `DONAT_METADATA_ENV_PREFIX`: `validate` and `serve` refuse, in the same words and naming the path, a `from_env` / `value_from_env` / `url_from_env` / `webhook_from_env` or a `{{VAR}}` template outside the prefix, and a literal connection string in `databases.yaml`; the deployment's own database stays reachable | a declaration must not read `DONAT_AUTH_SESSION_KEY` or the serving database URL into a request | `crates/server/src/metadata_env.rs`, conformance `metadata_env::` |
| `DONAT_POOL_MAX_CONNECTIONS_CEILING`: `pool_settings.max_connections` above it and `statement_timeout: 0` are refusals | a declaration cannot exceed the budget its Postgres role was given | `crates/server/src/pool_ceiling.rs`, conformance `metadata_env::` |
| An `!include` that resolves outside the metadata directory being loaded is refused, symbolic links included; `extends:` stays a composition an operator writes | a metadata directory is a boundary; a bundle includes only its own files | `crates/metadata/src/loader.rs` |
| `donat migrate` sets `lock_timeout` per migration (`DONAT_MIGRATE_LOCK_TIMEOUT_SECONDS`, default 5, `0` for none) | an `ALTER` queued behind a long read must not stall a table for the Job's whole deadline | `crates/server/src/migrate.rs` |
| `__Host-` prefix on the sign-in flow cookie over HTTPS, as the session cookie already has | a page on a sibling host must not complete somebody else's sign-in | `crates/server/src/auth/flow.rs` |
| `donat auth invite` hands back the open invitation rather than minting a second, and takes `--expires-in` | a retried first invitation must not mint a second live link | conformance `auth_login::` |
| A command permission `check` over a relational `insert_many` reads the row that was written, not the step's narrowed `returning` | found by the first application that seeded rows for a caller: a deploy-time mistake surfacing as sqlstate 42703 at request time | `crates/sqlgen`, conformance `commands::` |
| Chart: `metadata.source: bundle` — an init container fetches an archive by URL (plain, or from a Secret when presigned), verifies `sha256:` and unpacks it into an emptyDir the engine and the Job read; NetworkPolicy, ResourceQuota and LimitRange templates, off by default | a release larger than a ConfigMap, pinned by digest; a namespace isolated by policy, not by name | `scripts/check_helm_chart.py` |

## Alternatives

| Option | Why Not |
|--------|---------|
| One engine process serving many organizations, chosen by host | Everything listed under Context becomes a map keyed by organization; one organization's metadata defect or expensive statement reaches every other; loading a new organization into a running process is a runtime configuration surface, which the engine has deliberately never had. |
| Organizations as tenants (`tenancy.yaml` one level up) | A tenant shares the schema and the permissions. Organizations share nothing, and an organization needs tenants of its own. |
| Schema per organization in one database | The engine's own `donat` schema is one per database, so two organizations would share sessions, journals and processes. |
| The engine reads its metadata from a table | A runtime configuration surface by another name. |
| The service in this repository | The engine is Apache-2.0; the service's cells, plans and provisioning are the business, and its threat model is a map. It is private, and pins this repository by version. |

## Consequences

- The engine isolates organizations by being deployed once per organization;
  the work it takes is the table above, each row a test here, none of it
  specific to the host.
- The engine may be run at different versions by different organizations;
  nothing here assumes a single serving version.
- The service's own design — accounts, drafts, releases, cells, the
  provisioner and the threat model it answers — is recorded in
  `donatlabs/cloud` (`knowledgebase/decisions/001-*`, `specs/001-*`).
