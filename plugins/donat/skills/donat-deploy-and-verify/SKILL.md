---
name: donat-deploy-and-verify
description: Use when setting up a local donat stand, wiring CI, deploying, writing tests for a donat app, or diagnosing an empty result, a rejected request or a parked process.
---

# Running and verifying an application

## The order, and why it is the order

```sh
donat migrate  --migrations-dir /usr/share/donat/migrations   # the engine's own donat.* schema
donat migrate  --migrations-dir migrations                     # this application's schema
donat migrate  --migrations-dir /usr/share/donat/migrations \
               --metadata-dir metadata --source default        # Process revisions, if any
donat validate --metadata-dir metadata              # metadata against the real schema
donat serve                                         # reads both, runs neither
```

`serve` starts after the migrations have finished (compose:
`condition: service_completed_successfully`; the chart: a pre-upgrade Job).
At boot it waits for a database that is not up yet, or for the engine's own
schema while `migrate` is applying it — not for the application's tables: a
tracked table the database does not have is a metadata error, said at once.

The first line is the engine's own schema — cron state, command claims, Process
journals — which ships **inside the image** at `/usr/share/donat/migrations`, beside
the binary that applies it. Nothing to vendor and nothing to mount. It is not
optional for any deployment: the serving engine checks its helpers at boot
(`donat.check_violation` among them) and refuses to start without them, however
little of the format the metadata uses. The two sets keep separate histories,
so an application migration may share a version with one of the engine's.
Before an upgrade, `donat migrate --migrations-dir <dir> --check` (each set)
says what would be applied and what would be refused, and changes nothing;
a run names every divergence before it applies anything.

`validate` checks metadata against the schema **as it actually is**, so running
it before `migrate` passes for the wrong reason. Both belong in CI and in the
deploy pipeline; a metadata error must be a deploy failure, never a request
failure.

What `validate` catches: a permission naming a column that does not exist, a
validator whose expression cannot type-check against the declared nullability,
a command step writing an untracked table, a decision-table test case that does
not hold, an MCP tool published for a role the table does not grant. It is the
closest thing this architecture has to a compiler — treat a red `validate` the
way you would treat a compile error.

It also refuses what `serve` would refuse at start-up about how a session is
resolved — the login settings without `DONAT_AUTH_SESSION_KEY`, an unusable
`DONAT_GRAPHQL_JWT_SECRET`, one key for both, no way in at all — so run it with
the same `DONAT_*` environment the engine gets, not just a database URL.
Metadata served by a program that embeds the engine takes `--embedded`. A
second Postgres source's schema goes to its own database with
`donat migrate --schema-only --metadata-dir metadata --source <name>
--migrations-dir <dir>`, before that source's Process revisions and
`validate --source <name>`.

It also proves what an agent is told (`knowledge/`, see `donat-api-surfaces`),
once per role each file names: a rule's `applies_to` is something that role
reaches through the tools published to it, and a worked example is a call its
tool accepts from that role. The serving engine runs the same proof at boot
and does not start on a failure, so a knowledge file is never quietly withheld
from a role it names. Where `context.store_query` lets a role's agent
remember, it also checks that the engine's own `donat.stored_query` is in the
database — the engine's migrations create it — and says which command does
when it is not.

## Changing a running compose deployment

A compose deployment changes by replacing the engine container, and the
obvious commands replace it **before** anything checks the change:
`docker compose restart engine` and `docker compose up -d --force-recreate
engine` both stop the running engine first. If the new metadata is wrong, the
new engine refuses to start and nothing is serving. Compose's `depends_on`
does not help here — it orders the start of the new container, not the stop of
the old one (measured: the old container was gone while the check was still
failing).

Give the stand a one-shot `check` that runs `donat validate --metadata-dir
/metadata` with **the engine's whole environment** (one YAML anchor for both),
the same image and the same metadata mount; make it `depends_on` every
one-shot that prepares the database (the migrations, a `deploy` step that
activates Process revisions), and make the engine `depends_on` it with
`condition: service_completed_successfully`. Then apply a change in this
order:

```sh
docker compose run --rm check      # re-runs the one-shots it depends on, then validates
docker compose up -d --no-deps --force-recreate --wait engine
```

`run` (without `--no-deps`) starts what `check` depends on — the database if
it is down, and every migration or deploy one-shot again — but never the
engine, which nothing it depends on names. Stop at a refusal: the old engine
is still serving; read the `check` output, fix the declaration, run the first
line again. The second line replaces only the engine (`--no-deps`), and
`--wait` is the proof it started.

In this repository that is `make apply`; `examples/petshop` (with its
`deploy` step) and the root `docker-compose.yml` are the pattern, and
`scripts/check_compose_gate.py` refuses a stand whose engine does not wait on
such a check or whose check sees less than the engine. It is the compose twin
of the Helm chart's pre-upgrade Job. Migrations run against the live database
before the swap, and the old engine keeps serving the schema they leave
behind: add a column or table in one release and drop or rename what the old
metadata names only in a later one.

What `check` proves is what `validate` checks — the metadata against the
schema, every credential the metadata names, how sessions are resolved, what
agents are told. It does not reach the object store, a provider or the port:
those are `serve`'s, and `--wait` (or `/healthz`) is how you know the new
engine is up. `donat test` belongs before all of this, in CI: it needs a
database of its own, not the deployment's.

## Local stand

```sh
docker build -t ghcr.io/donatlabs/donat:latest .
cd examples/petshop
docker compose up          # engine, Postgres, object store, mock providers
docker compose down -v     # reset, dropping the seeded volume
```

Copy `examples/petshop-rest/docker-compose.yml` for a new application — it is
the smaller of the two and has no provider stubs to strip out.

## Environment

The ones that shape behaviour rather than merely point at things:

| Variable | Meaning |
|---|---|
| `DONAT_GRAPHQL_DATABASE_URL` | the Postgres source |
| `DONAT_METADATA_DIR` | the metadata directory to boot from |
| `DONAT_PORT` | listen port |
| `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` | the role an unauthenticated request runs as; unset means such a request is rejected |
| `DONAT_GRAPHQL_JWT_SECRET` | JWT verification config — how role and session variables are established |
| `DONAT_GRAPHQL_AUTH_HOOK` | a service that resolves the session instead, given the request's headers |
| `DONAT_AUTH_SESSION_KEY`, `DONAT_AUTH_PUBLIC_URL` | the engine's own login: the key turns it on and signs sessions; the URL is the origin a browser uses |
| `DONAT_AUTH_PASSWORD`, `DONAT_AUTH_SIGNUP_ROLE`, `DONAT_AUTH_SESSION_DURATION`, `DONAT_AUTH_CLIENT_IP_HEADER` | password sign-in, open registration into one role, how long a session lasts, which header a proxy in front writes the client's address to |
| `DONAT_SSO_*` | single sign-on providers (`GOOGLE`, `MICROSOFT`, `GENERIC`) and how their claims become roles — see `donat-authentication` |
| `DONAT_UI_DIR` | a directory of built platform-UI files the engine serves itself; unset or empty serves none |
| `DONAT_GRAPHQL_ENABLED_APIS` | restrict the mounted surfaces, e.g. `graphql` |
| `DONAT_GRAPHQL_ENABLE_ALLOWLIST` | serve only saved operations |
| `DONAT_REQUEST_TIMEOUT_SECONDS`, `DONAT_PG_STATEMENT_TIMEOUT_SECONDS` | request and statement bounds |
| `DONAT_UPSTREAM_MAX_BODY_BYTES` | ceiling on upstream response bodies |
| `DONAT_PG_SSL_ROOT_CERT` | TLS to Postgres |
| `DONAT_SHUTDOWN_GRACE_SECONDS`, `DONAT_SHUTDOWN_READINESS_DELAY_SECONDS` | the two-phase drain |
| `DONAT_PROCESS_WORKERS_DISABLED`, `DONAT_PROCESS_POLL_MILLISECONDS`, `DONAT_PROCESS_TRANSITION_CONCURRENCY` | process worker runtime |
| `DONAT_GRAPHQL_MAX_ACTIVE_SUBSCRIPTIONS`, `DONAT_GRAPHQL_MAX_CONCURRENT_SUBSCRIPTION_POLLS` | live-query bounds |
| `DONAT_LOG_FORMAT` | structured logging |
| `DONAT_SECRETS_REFRESH_SECONDS` | read secret-store references again on this interval, so a rotated credential needs no restart (see below) |

Secrets referenced from metadata (`value_from_env:`) are read from the same
environment. Never put a credential in a metadata file. Where the company
keeps secrets in a store, the variable's **value** is a reference and the
declaration does not change: `vault://<mount>/<path>#<key>` (HashiCorp
Vault), `awssm://<secret-name-or-ARN>#<key>` (AWS Secrets Manager),
`azkv://<vault>/<secret>#<key>` (Azure Key Vault) or
`gcpsm://projects/<p>/secrets/<s>#<key>` (Google Secret Manager), each signed
in with the credentials the cloud's own environment provides (IRSA or Pod
Identity, AKS workload identity, GKE workload identity). The engine reads
them at start-up; one it cannot read stops the start, naming the variable.

When the company rotates a secret in the store, set
`DONAT_SECRETS_REFRESH_SECONDS` (chart: `secrets.refreshSeconds`; 300 is a
good start, 60 or more recommended, 1 or more accepted) and the engine reads
every reference again on that interval. A credential the engine reads where it
uses it takes the new value on the next call, with no restart: an MCP
upstream's `credential.header`, a `value_from_env` header of an action, cron or
event trigger, a connector instance's `headers`, `secret_key`,
`webhook_secret` or `secrets`, an inbound REST endpoint's secret, an OTLP
header whose own value in `DONAT_OTLP_HEADERS` is a reference (not the whole
variable). A store that fails keeps the last value read; alert on
`donat_secret_refresh_failures_total{variable}`, and
`donat_secret_rotations_total{variable}` shows each change. **Still a rolling
restart:** a database URL (`DONAT_DATABASE_URL`, a source's `from_env`),
`DONAT_AUTH_SESSION_KEY`, `DONAT_CREDENTIAL_KEY`, `DONAT_GRAPHQL_JWT_SECRET`,
`DONAT_SSO_*` secrets, TLS material, file storage keys, a connector's
`base_url`, a connector's or MCP upstream's OAuth2 client id and secret — the
start-up log names each such reference, and a change to one is logged as
needing a restart. Do not tell the person a database password rotates by itself.

The first person of a deployment that uses the engine's login is created at
deploy time, beside `migrate`, not over HTTP:

```sh
donat auth user --email operator@example.com --role operator     # idempotent
printf '%s\n' "$PASSWORD" | donat auth set-password --email operator@example.com --no-change-required
donat auth invite --email someone@example.com --role staff       # prints a one-time link
```

Without `--no-change-required`, a password set from the command line is one the
operator knows, and its first sign-in may do nothing but change it; pass the
flag only where the password is the operator's own (a stand's `.env`).

`DONAT_AUTH_PUBLIC_URL` is the address a **browser** uses: sessions are issued
in its name, `/sso/callback` on it is what a provider must have registered,
and its scheme decides whether the cookies are `Secure`. A wrong one is a
login that succeeds and a session nothing accepts.

## Authentication and roles

In production, issue a JWT carrying the role and the session variables. The
role selects the permission set; the session variables (`x-donat-user-id` and
friends) are what row filters compare against, and a client cannot influence
them.

A boot with none of `DONAT_GRAPHQL_JWT_SECRET`, `DONAT_GRAPHQL_AUTH_HOOK` or
`DONAT_GRAPHQL_UNAUTHORIZED_ROLE` **refuses to start**: it could resolve a
session for nobody. For a local stand, the cheapest of the three is a token you
sign yourself (`examples/mint-token.sh`), sent like any other:

```bash
TOKEN=$(examples/mint-token.sh customer customer-1)

curl -s localhost:8080/v1/graphql \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $TOKEN" \
  -d '{"query":"{ orders { id order_status } }"}'
```

A request that names **no** role is not privileged: it falls back to
`DONAT_GRAPHQL_UNAUTHORIZED_ROLE`, or is rejected with
`x-donat-role header is required`. There is no admin role, so "run it as
nobody to see everything" is not a thing that exists.

## Health and drain

- `/healthz` — liveness. Is the process alive?
- `/readyz` — readiness. Should the load balancer send traffic?

They are separate on purpose. On `SIGTERM` the engine fails readiness first,
waits `DONAT_SHUTDOWN_READINESS_DELAY_SECONDS` for the load balancer to notice,
then drains in-flight work within `DONAT_SHUTDOWN_GRACE_SECONDS`. Point the
rolling deployment's readiness probe at `/readyz` and its liveness probe at
`/healthz`; wiring both to the same endpoint defeats the drain.

`/v1/version` reports what is running.

## Metrics and traces

Where the company runs an OpenTelemetry Collector, a Datadog Agent or Grafana
Alloy, set `DONAT_OTLP_ENDPOINT` to its OTLP/HTTP address with no path
(`http://otel-collector:4318`; the engine adds `/v1/metrics` and `/v1/traces`).
It pushes the counts `/metrics` serves and a span per request, with a child per
SQL statement and outbound call: the counts every `DONAT_OTLP_INTERVAL_SECONDS`
(30), the spans every 5 seconds, and both once more on a stop.
`DONAT_OTLP_HEADERS` is `name=value,name=value` for an intake's key, values
percent-encoded as in `OTEL_EXPORTER_OTLP_HEADERS` (`authorization=Basic%20…`;
a value may be a `vault://`-style reference);
`DONAT_OTLP_SERVICE_NAME` defaults to `donat`. In the chart: `otlp.endpoint`,
`otlp.headersSecret`, `otlp.propagate`. A caller's `traceparent` is continued,
and passed on: an MCP upstream, an action handler or a remote schema called
inside a traced request receives `traceparent` naming the engine's client span
for that call, so the company's own tracing shows the call under the request.
Nothing else of the caller's trace context (`tracestate`, `baggage`) goes on.
A `traceparent` an action declares in its `headers` is sent as declared.
`DONAT_OTLP_PROPAGATE=false` (chart: `otlp.propagate: false`) keeps the spans
and stops the header; any value but `true` or `false` is refused. Process
connector calls send none. Spans never carry
a query, a variable, a token or a raw path, so nothing needs redacting. A
collector that is down fails no request: it shows as
`donat_otlp_export_failures_total` and a warning in the log. An endpoint with
a path, or not http(s), is refused by `validate` and by the boot.

## Testing an application

An application's tests are declarations too. A `*_test.yaml` sits beside the
metadata file it exercises — `public_orders.yaml` → `public_orders_test.yaml`,
`flows/checkout-payment.yaml` → `flows/checkout-payment_test.yaml` — the way Go
keeps `_test.go` beside the source. The loader never boots a test file as
metadata. `donat.test.yaml` at the application root says what the engine needs:

```yaml
metadata: metadata
migrations: migrations
# base_tests: false    # an overlay (extends.yaml) runs its bases' tests unless this says not
engine_env:
  PETSHOP_PAYMENT_BASE_URL: ${providers}      # the runner's provider stub
  PETSHOP_PAYMENT_API_TOKEN: test-token
```

```sh
donat test --app-dir . --database-url postgresql://postgres:postgres@127.0.0.1:5432/postgres
donat test --filter checkout          # cases whose <file>::<name> contains it
```

Every test case gets a fresh database, both sets of migrations, the Process
revisions, and the real binary serving the metadata; a role comes from the
runner's authentication hook, which turns `X-Donat-Role` / `X-Donat-User-Id`
into a session. Steps, in the order they run:

```yaml
vars: { customer: customer-1 }                           # constants, as ${customer}
tests:
  - name: a shopper checks out and the process authorizes the order
    steps:
      - providers: !include ../testdata/providers.yaml   # path → 200 body; a list is a queue of {status, body}
      - sql: insert into cart (customer_id) values ('customer-1') returning id
        capture: { cart_id: id }                         # ${cart_id} in every later step
      - as: { role: customer, user: customer-1 }
      - graphql: 'mutation { start_checkout(cart_id: ${cart_id}, request_id: "…") { cart_id } }'
        expect: { data: { start_checkout: { cart_id: "${cart_id}" } } }   # subset; matchers below
      - await: { terminal: checkout_payment, expect: { payment_status: authorized } }
      - await: { receptive: return_refund, state: await_support_decision }  # before sending a signal
      - await: { failed: checkout_payment, expect: { code: tax_quote_unavailable } }  # a declared fail terminal
      - await: { row: grooming_booking, capture: { booking_id: id } }
      - sql: select status from payment where order_id = '${order_id}'
        expect: [{ status: authorized }]                 # as many rows as listed
      - sql: insert into cart_line (cart_id, variant_id, quantity) values (1, 1, -1)
        error: check_violation
      - calls: { path: /v1/payment-authorizations, count: 1, body: { currency: USD } }
      - hold: /v1/payment-authorizations                 # act while the engine is mid-call …
      - await: { held: /v1/payment-authorizations }
      - release: /v1/payment-authorizations              # … then let it finish
      - deliver:                                         # a provider's webhook, signed as it signs
          connector: stripe                              # → /v1/connectors/stripe/webhooks
          signed: stripe                                 # Stripe-Signature: t=…,v1=…
          secret_env: STRIPE_WEBHOOK_SECRET              # from donat.test.yaml's engine_env
          body: { id: evt_1, type: checkout.session.completed, data: { object: { … } } }
        status: 204                                      # the default; a forged signature is 400
      - url: /v1/graphql                                 # the conformance fixture shape, compared exactly
        headers: { X-Donat-Role: anonymous }
        query: { query: "{ customer { id } }" }
        response: { errors: [ … ] }
      - url: /mcp                                        # a value the engine chose: capture it
        headers: { X-Donat-Role: staff, X-Donat-User-Id: alice }
        body: { jsonrpc: "2.0", id: 1, method: tools/call, params: { name: mark_pet_sold, arguments: { pet_id: 2, price: 420.00 } } }
        capture: { call_id: /result/structuredContent/approval/id }   # name → JSON pointer
        response:                                        # exact, but `${call_id}` matches what is there — never on isError/status/code/error(s)
          jsonrpc: "2.0"
          id: 1
          result: { isError: false, structuredContent: { approval: { id: "${call_id}", status: pending, … } } }
      - for:                                             # a table: the same steps, one row per example
          - { role: customer, field: update_orders }
          - { role: staff, field: update_refund }
        do:
          - as: { role: "${item.role}" }
          - graphql: "mutation { ${item.field}(where: {}, _set: {}) { affected_rows } }"
            expect: { errors: [{ message: "field '${item.field}' not found in type: 'mutation_root'" }] }
```

Matchers in an `expect`: `@any`, `@present`, `@uuid`, `@number`, `@string`,
`@bool`, `@gt N` / `@gte N` / `@lt N` / `@lte N`, `@regex R`, `@len N`.

That `for` is the whole of what the format takes from a programming language.
There is no `if`, no expression, no nested loop, no loop over a computed
value — and there will not be. A test that seems to need one is a check that
belongs elsewhere: a decision table's `test_cases`, a validator, a CHECK
constraint, or, rarely, a Rust test in `crates/server/tests` that says why it
could not be data.

`await` polls the journal, never the clock; a failure prints the durable
process state and names the engine log. `terminal` waits until no instance of
the process is running — a record changed twice starts two — and `expect`
matches one of them; `held` takes a `count` when more than one request must be
parked before the test goes on. One wire detail: a connector
percent-encodes every non-alphanumeric byte of a path slot, so a uuid's
hyphens travel as `%2D` — a `calls` path built from a captured id needs
`SELECT replace('${id}', '-', '%2D')` first. A whole-string `${name}` keeps the
captured value's type, so a captured amount reaches a provider body as a
number.

**Test the refusals, not just the successes.** A permission is only proven by
the request it turns away. For every role and table, assert at least:

1. the role sees its own rows,
2. a *different* session's rows are absent — an empty list, not an error,
3. a role with no permission gets the access-denied contract,
4. a validator's message comes back verbatim, with code `validation-failed`.

For what an agent is told (`knowledge/knowledge_test.yaml`, beside the rules
and examples), assert:

- a role a rule or an example does not name calls `get_instructions` or
  `recall_queries` and the file is not in the answer — pin the whole answer,
- a role outside `context.permissions` calls a context tool and is refused.

For what an agent stores (`mcp_test.yaml`, beside an `mcp.yaml` that declares
`context.store_query`), assert:

- the person who stored a pair recalls it, with `source: agent`,
- another person in the same role asks the same question and is not shown it,
- a call the role's tool would refuse is not stored, and neither is a call
  to a tool the role holds that writes (an insert, an update, a saved
  mutation, an action) — a `sql:` step on `donat.stored_query` after the
  refusals,
- a role the block does not name cannot call `store_query`,
- a fact `remember_fact` keeps is recalled by the same person and not by
  another, and a newer one on the same topic replaces it.

Store one accepted call first in each refusal case: without it the refusals
pass on a deployment that never declared the block.

A `url: /mcp` step is compared without `result.content`, and when the expected
result says `isError: true` nothing else of it is compared — so a successful
tool result is asserted in full under `structuredContent`, and a refusal as
`isError: true` alone.

For commands and processes, assert:

5. a replayed idempotency key returns the original result and writes nothing new,
6. a guard that should fail rolls back **every** step, not just its own,
7. a process reaches its terminal state, and its failure branches are reachable —
   route a provider stub to an error (`providers` with a `[{status: 503}]`
   queue) and assert the `fail` code.

The petshop's tests under `examples/petshop/metadata/**/*_test.yaml` are the
model, and `examples/petshop-mcp/metadata/knowledge/knowledge_test.yaml` for
knowledge and `examples/petshop-mcp/metadata/mcp_test.yaml` for what an agent
stores; `scripts/check_app_tests.py` refuses a table that grants a role
something, a `knowledge/` directory, or an `mcp.yaml` that declares
`context.store_query`, without a test beside it.

## What agents stored

```sh
donat memory list   --source default [--subject <id>] [--role <r>] [--tenant <t>]
donat memory forget --source default --id <uuid>            # the pair, and the call it replaced
donat memory forget --source default --subject <id> --confirm <id>   # everything one person stored
donat memory forget --source default --expired              # what expired; for a deployment that no longer declares store_query
donat memory dump   --source default --out review/          # example files to review; see below
```

Deploy-time commands over `donat.stored_query`; there is no HTTP surface for
it and no role reads it. `list` prints no arguments unless given
`--with-arguments`: they may hold a person's data. Expired pairs are removed
by the engine on its own while the block is declared; nothing here needs
scheduling. `forget --expired` is for a deployment that took the block out,
where nothing sweeps any more.

`dump` writes example files and shares nothing by itself. Every file it
writes carries `source: stored query`, and **a directory holding such a file
does not load** — not for `validate`, not for the engine, not for another
`donat` command. The person reads each file and replaces that line with a
source of their own; that edit is the review, and it is theirs to make, never
yours to make for them. A dump never rewrites a file a person wrote or
reviewed: a stored call for a question such a file already asks is written
beside it as `<name>-2.md`, and the command says which file it left alone.
Dump into a directory of its own and move in what is kept, or dump into
`metadata/knowledge/examples` and review before anything else.

## Inspecting a running process

```sh
donat process inspect        --source default --instance <uuid>
donat process verify-history --source default --instance <uuid>
```

Both are read-only; `verify-history` exits non-zero on an inconsistency. There
is deliberately no admin HTTP surface for the journal. If an operator needs to
*list* instances, the supported route is to declare the `donat.process_*`
tables as ordinary tables with an ordinary per-role `select_permission` — a
permission, not a bypass.

## Common failures

| Symptom | Cause |
|---|---|
| Empty result where rows exist | the row filter, usually a session variable that is not what you think — echo it back in a query first |
| `no authentication was supplied and this deployment sets no unauthorized role` | nothing verified the request, and no unauthorized-role configured |
| `Authentication hook unauthorized this request` | the hook refused it, and no unauthorized-role configured |
| `validate` says `serve would refuse to start: no session can be resolved` | it ran without the engine's session settings — give it the same environment as the engine (a JWT configuration, an auth hook or the engine's login). Never add `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` just to quiet it: that serves every unauthenticated request as that role |
| `validate` fails on an expression | a nullable column read without `not_null:` / `when_present:` — see `donat-validators` |
| Upsert rejected | `on_conflict.constraint` does not name a real unique constraint |
| `revision ... is not deployed as active`, retrying forever | the Process deploy step was skipped — the `migrate` that also reads `--metadata-dir` |
| An error naming a `donat.*` table nobody recognises | the engine's own migrations were not applied — the `migrate` run against `/usr/share/donat/migrations` is missing |
| Duplicate provider effect | a mutating connector operation with no `provider_idempotent` evidence, or a retry window longer than the provider's key retention |
| Process parked forever | a `wait` with no `deadline`/`on_timeout`, or a `request` error class with no route |
| `knowledge/ is declared but mcp.yaml has no context section` | rules or examples exist and nothing publishes them — add `context:` with the roles that should be told |
| `tool ... is not published to role ...`, naming a knowledge file | the file's `roles:` include one its tool is not published to — narrow `roles:`, or publish the tool to that role on purpose |
| `context.store_query needs donat.stored_query in source ...` | the engine's own migrations were not applied to that database — run the `migrate` against `/usr/share/donat/migrations` |
| `context.store_query is published to ..., the role an unauthenticated request runs as` | the block names the role `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` sets; a stored pair belongs to a person — name only roles a token grants |
| `store_query needs to know who is storing` | the request carries no `X-Donat-User-Id`, or an empty or `null` one — map the token's subject to it, or name the variable that holds it with `subject:` in the block |
| `tool ... is not published to role ...`, from `store_query`, for a tool the role is listed | the tool writes — an insert, update or delete tool, a saved mutation, an action. Only a call that reads can be stored; nothing to declare |
| `source ... marks a file ... wrote from what an agent stored, and nobody has reviewed it` | a dumped example nobody has reviewed is in `knowledge/examples` — the person reads it and replaces the `source:` line with their own, or the file is removed |
| `context.store_query.subject ... names a role, not a person` / `... is the tenant of tenancy.yaml` | `subject:` must be the variable that holds a person's id; a role or the tenant would give everyone in it one memory |
| `table ... is tracked in source ...`, naming `donat.stored_query` | the engine's own table was added to a source's tables — remove it; the pairs are read with `donat memory list` |
| A published MCP tool is missing or refused in one client and fine in another | its name has a dot or another character outside letters, digits and `_` — the engine accepts it, some clients do not |

## Files to read

- [`examples/petshop-rest/docker-compose.yml`](https://github.com/donatlabs/donat/blob/main/examples/petshop-rest/docker-compose.yml)
  — the smaller stand; copy this shape for a new application
- [`examples/petshop/docker-compose.yml`](https://github.com/donatlabs/donat/blob/main/examples/petshop/docker-compose.yml)
  — the full one: engine, Postgres, object store, mock providers, and every env var in
  context
- [`migrations/README.md`](https://github.com/donatlabs/donat/blob/main/migrations/README.md)
  — the deploy order, and why it is that order
- [`crates/conformance`](https://github.com/donatlabs/donat/tree/main/crates/conformance)
  — how the project itself drives the real binary over HTTP; the model for an
  application's own black-box tests
