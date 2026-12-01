---
name: donat-multitenancy
description: Use when an application serves more than one customer organisation - declaring tenancy.yaml, per-tenant isolation, in-tenant grants (iam.yaml), plan ceilings (quotas.yaml), or composing a platform layer over a domain with extends.
---

# Multitenancy

A tenant is not a column you remember to compare in every permission of every
table. It is one declaration, and the compiler does the rest.

That distinction is the whole skill. A hand-rolled tenant repeats the same
predicate in the `filter` and the `check` of every permission of every table,
and the sixtieth table is the one somebody forgets. Here, forgetting stops the
deployment instead.

## The declaration

`metadata/tenancy.yaml`:

```yaml
source: default
binding: row_key            # one database, a tenant column on every table
variable: X-Donat-Tenant-Id
trust: jwt_claim            # a verified token, and nothing else
key: tenant_id

registry:
  table: { schema: public, name: store }
  key: id
  status: { column: status, serving: [active] }

# A table whose tenant key has another name.
keys:
  - { table: { schema: public, name: store }, key: id }

# A table that genuinely belongs to no single tenant.
exempt:
  - table: { schema: public, name: plan }
    shared: read_only
```

Once that exists, a permission written `filter: {}` means **every row of my
tenant**. Nested selections, Relay, subscriptions, REST, MCP, commands and
durable processes inherit it, because the predicate is added at the one point
every table resolution passes through.

## Two properties, and both are deploy-time

**Forgetting a table stops the deployment.** Every tracked table in the
tenanted source either carries the key, or names itself under `keys:` because
its key is spelled differently, or under `exempt:` because it belongs to
nobody. A table that says none of the three fails `donat validate` and refuses
to boot, naming itself.

**The tenant is a claim, never a header.** It arrives the way a role does, from
a verified token or an authentication hook. `X-Donat-Role` selects among roles
a token already granted; there is nothing for a tenant header to select among,
so no header names one. A request that cannot say which tenant it is in is
refused, not answered with an empty page. With the engine's own login the
tenant is the `tenant_id` of the person's row in `donat.auth_user`, and a
session carries it under the variable `tenancy.yaml` names; with an outside
issuer's tokens it is a claim your `claims_map` maps. See
`donat-authentication`.

## Nesting: every level is scoped on its own

A nested selection resolves the *remote* table's permissions, so a three-level
query gets three independent predicates:

```sql
FROM "public"."product"  WHERE "tenant_id" = '…'   -- level 1
  FROM "public"."review"   WHERE … AND "tenant_id" = '…'   -- level 2
    FROM "public"."comment"  WHERE … AND "tenant_id" = '…' -- level 3
```

Depth inherits nothing. That is the point: a child row whose foreign key
points into another tenant — through a bug, a migration or a race — is turned
away by its own key rather than admitted by its parent's. Make the database say
the same thing from the other side by giving cross-tenant references composite
foreign keys, `(tenant_id, id)`.

## `exempt` is a decision, not an escape

| Spelling | Means |
|---|---|
| `shared: read_only` | Platform reference data. A write permission on it for a tenant-facing role is refused at load. |
| `scope_via: <relationship>` | Reached through a relationship that is itself scoped, rather than by a key of its own. |

Putting the registry table under `exempt:` instead of `keys:` would publish
every tenant to every tenant. It is keyed by its own identifier because its
rows each belong to exactly one tenant — the one they are.

## Commands and processes

A command declares where its tenant comes from:

| Spelling | Use |
|---|---|
| `tenant: none` | the default |
| `tenant: establishes` | registration: the command creates the tenant it then writes into |
| `tenant: { from: <step> }` | the tenant is read from a row an earlier step resolved |

From the tenant step onward the command *has* a tenant, and everything after
it is scoped by that value exactly as a session-scoped command is scoped by
its claim: a `select_one`/`select_many` is bounded by it and gated by the
registry, an `update`/`delete` carries it in its predicate, an `insert` takes
it as a preset. Before the tenant step there is nothing to scope by, so a
write or a read of a tenanted table placed there is refused at deploy, naming
the step to move it after; a read of a `shared` table before it is fine. The
tenant step itself may be `tenant: unscoped` only where `unscoped_steps:
audited` is declared, and `donat validate` lists every such use.

This is what lets a service identity — a connector holding a
`client_credentials` token with no tenant claim — resolve its tenant in its
first step (an unscoped `select_one` on a mapping table keyed by the external
account) and then read and write inside that tenant in the same statement.

The tenant joins every command idempotency scope and rides with a durable
process instance, so two tenants that pick the same idempotency key do not
replay each other's results, and a restarted instance keeps its tenant. What
an agent stored through `store_query` (`donat-api-surfaces`) is keyed by the
tenant too — the same person in another tenant is not shown it — under the
registry's own spelling of the key, whatever spelling a token claimed it in,
and `donat tenancy erase` and `donat tenancy export` cover it. A call an
agent made that waits for approval (`approval:` in `mcp.yaml`) is kept per
tenant the same way: an approver of another tenant is listed nothing and
cannot decide it, and erase and export carry the requests with the tenant.

## In-tenant authorization: `iam.yaml`

Tenancy answers *which store*. It does not answer *what this person may do
inside it*, and two people holding the same compiled role often differ.

**A compiled role is the shape** — which tables and operations exist at all. It
lives in metadata, in git, and changes by deploying. **A grant is the scope** —
rows the tenant writes for its own people, so access changes without a deploy.

```yaml
grants:
  table: { schema: public, name: iam_grant }
  subject: { column: user_id, variable: X-Donat-User-Id }
  tenant:  { column: tenant_id }
  action:  { column: action }
governed_roles: [staff]
wildcards: ["{resource}:*", "*:{verb}", "*:*"]
actions:
  default: { select: "{table}:read", insert: "{table}:create" }
```

Wildcards are expanded at deploy into equality lists an index answers; nothing a
merchant wrote is ever executed as a pattern. `reserved_actions` are barred by
the database on the table the tenant writes, not by whichever command happens
to write the row — so a role able to grant actions still cannot grant itself
platform ones.

Workers hold no grants, and shoppers are not staff: putting `customer` or
`anonymous` under `governed_roles` denies every request they make.

## Plan ceilings: `quotas.yaml`

A ceiling is a layer over the domain's own insert permission, never an edit to
it. The counter moves **inside** the statement that performs the write — a
`COUNT(*)` taken beforehand is the version everybody writes and the one that
does not hold, because under READ COMMITTED every concurrent writer reads the
same pre-lock count and every one of them passes.

`donat validate` refuses a plan ceiling no entitlement consumes, and refuses a
command that writes a counted table without going through the entitlement.

## Composing a platform over a domain: `extends.yaml`

```yaml
extends:
  - path: ../../petshop/metadata
```

The domain is composed in, not copied, so there is no second copy to drift and
`git diff` against the base is the proof it was not edited. Merging **refuses
to override**: a collision is an error, never a silent replacement, because an
overlay that could quietly replace a base permission would make every audit of
the base meaningless.

The one exception is the permission-bounds policy, where the stricter of the
two answers wins — a base that requires unbounded permissions to declare
themselves must not be loosened by composing on top of it.

A base may be a package with its own MCP tools: `mcp.yaml` from both
directories is served, the base's tools first, and a tool, table tool or
upstream published twice is a collision. `context:`, `metrics:`, `preview:`,
`approvals:` and `journal:` come from one directory only. An overlay may not
ship an empty `mcp.yaml` to switch a publishing base off — composition only
adds. An upstream's pin (`mcp_upstreams/<name>.yaml`) lives beside the
`mcp.yaml` that declares it: run `donat mcp pin` against that directory.

`donat test` of the overlay applies each base's migrations first (the
`migrations` its `donat.test.yaml` names, or `migrations/` beside its
metadata) and runs the base's `*_test.yaml` against the composition too. An
overlay whose bases' tests describe them alone — one that adds tenancy, say —
sets `base_tests: false` in its `donat.test.yaml` and leaves those tests where
they live. `donat migrate` in production is still run once per directory,
base first.

## Isolation is not ownership

The commonest mistake, and one this repository made in its own example.

Tenancy separates customers of the platform. It says nothing about who owns a
row *inside* one tenant. In a marketplace, one store contains many sellers, and
scoping only by tenant gives every seller every other seller's orders — the
predicate is satisfied and the rows are still not theirs.

Ownership cannot be compiled the way a tenant is: the path to an owner differs
per table, and whether a table has one at all differs per role, because the
catalogue belongs to every shopper and to no seller. So it stays in the
permission's own `filter`, and what makes it reviewable is
`unbounded_permissions: declared` — see `donat-tables-and-permissions`.

## Making an existing schema multitenant

The declaration is short. The migration under it is not: Petshop's is 498 lines
for 16 lines of `tenancy.yaml`. Do not write them.

```
donat tenancy plan  --metadata-dir metadata [--backfill <tenant>] [--out migrations/]
donat tenancy check --metadata-dir metadata
```

`plan` reads the declaration, introspects the database and writes the
migration; you read it and commit it, as with any other. `check` writes
nothing and exits non-zero when the database is not what the declaration
implies, which makes it a CI gate for a schema that was written by hand.

`plan` will not decide three things, and names each instead: a view whose body
it cannot re-derive, a table that already holds rows and no `--backfill`, and a
unique key it cannot classify as chosen or issued. Settle those and re-run —
rescoping a natural key often reveals the next thing keyed by it, so two passes
is the normal shape rather than a failure.

What it derives, and what you are checking when you read its output:

**1. The key column, on every tracked table.** Every table in the tenanted
source either carries it, or is named under `keys:` because its key is spelled
differently, or under `exempt:` because it belongs to nobody. `donat validate`
names any table that says none of the three — run it and let it drive the list
rather than reading the schema yourself.

```sql
ALTER TABLE public.<t> ADD COLUMN tenant_id text NOT NULL;
CREATE INDEX <t>_tenant_id_idx ON public.<t> (tenant_id);
```

**2. Views.** A view is a table to the engine: tracked, therefore scoped,
therefore it must expose the key. Append the driving table's `tenant_id` to the
select list, and to `GROUP BY` where the view groups.

**3. Natural keys.** Anything unique that a person or an application *chose* —
a slug, a sku, an email, a customer id — becomes `(tenant_id, …)`. Anything
unique that the database or a provider *issued* — a `bigserial`, a `uuid`
default, a provider's payment id — stays as it is, because it is already unique
across stores.

**4. Everything keyed by what step 3 rescoped.** This is the step that gets
missed, and it is the one that turns isolation back into coupling.

Once `customer.customer_id` is unique only *within* a store, two stores
legitimately hold a customer with the same id — and a unique index over that
column anywhere else silently becomes a cross-store constraint. Petshop had
exactly one: `cart_one_open_per_customer ON cart(customer_id)`. One shopper,
two stores, and opening a cart in the first refused the cart in the second,
naming the constraint in the error.

This is why the generator exists rather than a checklist: it asks the database.
`donat validate` cannot help — it reads columns, not the reach of an index, and
the catalogue drops partial unique indexes on purpose. If you are checking its
work by hand, or working on a deployment that predates it, this is the query:

```sql
-- every unique index on a tenanted table that does not carry the tenant
SELECT t.relname, i.relname, array_agg(a.attname ORDER BY k.ord)
  FROM pg_index x
  JOIN pg_class i ON i.oid = x.indexrelid
  JOIN pg_class t ON t.oid = x.indrelid
  JOIN pg_namespace n ON n.oid = t.relnamespace
  JOIN LATERAL unnest(x.indkey) WITH ORDINALITY AS k(attnum, ord) ON true
  LEFT JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum
 WHERE x.indisunique AND n.nspname = 'public'
   AND EXISTS (SELECT 1 FROM pg_attribute ta
                WHERE ta.attrelid = t.oid AND ta.attname = 'tenant_id'
                  AND ta.attnum > 0 AND NOT ta.attisdropped)
 GROUP BY i.relname, t.relname
HAVING NOT ('tenant_id' = ANY(array_agg(a.attname)))
 ORDER BY t.relname;
```

Read the result with step 3 in hand: an index keyed on a surrogate id is fine,
an index keyed on a value you just made tenant-unique is not.

**5. References.** A foreign key into a table whose identity became
`(tenant_id, …)` becomes composite, so a row pointing across the boundary is
impossible in the database and not only in the predicate.

### When to stop and ask

`plan` refuses these by name; if you are writing the migration yourself, refuse
them the same way. Three shapes are not yours to decide:

- a **view you cannot re-derive** — anything past one driving table plus joins
  you can attribute. Say which view and what you could not follow;
- a **table that already has rows**, because `tenant_id NOT NULL` needs a value
  for them and only the owner knows which;
- a **unique constraint you cannot classify** as chosen or issued. Provider
  identifiers are the live example: global today because one deployment holds
  one provider account, and per-tenant connector credentials would change that.

A half-scoped migration reads as a finished one. Stopping with a named object
is the right outcome, and it is the same rule the engine follows when a tracked
table carries neither key nor exemption.

## Checklist

1. `tenancy.yaml` written; `donat validate` green — it names any table that
   carries no key and claims no exemption.
2. The tenant claim reaches the token, and a request without one is refused.
3. Cross-tenant foreign keys made composite in a migration.
4. Natural keys scoped per tenant — a slug unique in a store, not globally.
   Then every unique index over one of those columns, which is the step that
   gets missed and the one no validator catches.
5. Views redefined to carry the driving table's tenant key; a view is a table
   to the engine, therefore tracked, therefore scoped.
6. Two tenants, the same query, disjoint rows — and a write naming the other
   tenant's id lands in the caller's own.
7. A suspended tenant is refused, and the refusal is a different shape from an
   empty page.

## Files to read

- [`examples/pethub/metadata/tenancy.yaml`](https://github.com/donatlabs/donat/blob/main/examples/pethub/metadata/tenancy.yaml) — the whole declaration, commented
- [`examples/pethub/metadata/iam.yaml`](https://github.com/donatlabs/donat/blob/main/examples/pethub/metadata/iam.yaml) and [`quotas.yaml`](https://github.com/donatlabs/donat/blob/main/examples/pethub/metadata/quotas.yaml) — grants and ceilings
- [`examples/pethub/migrations/V20260819000002__pethub_tenant_column.sql`](https://github.com/donatlabs/donat/blob/main/examples/pethub/migrations/V20260819000002__pethub_tenant_column.sql) — what it costs in the database: the column and index on every table, views redefined, natural keys scoped, references made composite
- [`crates/conformance/tests/system/pethub.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/system/pethub.rs) — two tenants, one query, disjoint rows
- ADRs: [097 tenancy](https://github.com/donatlabs/donat/blob/main/knowledgebase/declarative-saas/decisions/097-a-tenant-is-a-compiler-layer-not-a-filter-somebody-remembered.md), [098 grants and quotas](https://github.com/donatlabs/donat/blob/main/knowledgebase/declarative-saas/decisions/098-a-compiled-role-is-the-shape-and-a-grant-is-the-scope.md)
