---
name: donat-schema-and-migrations
description: Use when adding or changing tables, columns, constraints or indexes in a donat application, or when a command needs a database constraint to stay correct under concurrency.
---

# Schema migrations

Versioned SQL applied by `donat migrate` (refinery). This is the **only** thing
that changes the database schema. The serving binary never runs DDL and has no
`run_sql` endpoint, so a schema change that is not a migration cannot happen.

## Naming

```
migrations/V{YYYYMMDDHHMMSS}__{description}.sql
```

For example `V20260613222215__create_widget.sql`. Applied in version order,
tracked in `refinery_schema_history`; re-running is idempotent. A run is
checked whole before anything runs: every version already applied under
another name is named, and nothing is applied while there is one. Each
migration then commits on its own (a value `ALTER TYPE … ADD VALUE` adds is
usable by the next migration only after it commits), so a run that fails
part way keeps what it committed and the next run resumes there. `donat migrate --migrations-dir <dir> --check` prints what would
be applied and what would be refused, and changes nothing — run it against the
database (or a copy) before an upgrade.

**Use a timestamp, not a counter.** Two branches that each add "the next"
migration both pick the same counter and collide on merge; two timestamps never
do.

Any integer that fits in `BIGINT` is accepted, so an existing sequential set
keeps working, and moving it onto timestamps is safe: `migrate` carries the
applied history onto the new versions by joining on the migration name. It
refuses to guess when a name does not identify exactly one migration on both
sides.

## Two sets of migrations, two histories

**The image ships the binary and the engine's migrations** — the runtime
stage copies `/usr/local/bin/donat`, the repository's `migrations/` to
`/usr/share/donat/migrations`, and the panel. Your application's migrations
are not in it: mount them. A `--migrations-dir` that does not exist is a hard
error ("reading migrations directory"), not a silent no-op.

What the binary *does* carry is a two-file bootstrap: cron state and the event
log are compiled in with `include_str!` and applied by every `migrate` run
whatever directory you give it. Everything else in the engine's own `donat.*`
schema — command claims, the durable Process journals, bounded fan-out — is in
the donat repository's top-level `migrations/`, and `crates/server/src/migrate.rs`
says so in as many words: those "must be applied through the explicit
`donat migrate --migrations-dir ...` path only."

Every deployment runs `migrate` **twice**: the engine's own set first, then the
application's. This is not advice — the serving engine checks at boot that its
helpers exist (`donat.check_violation` among them) and refuses to start
otherwise, whatever the metadata uses. The compiled-in bootstrap covers only
cron state and the event log, and its own source comment says nothing more may
be added to it.

`examples/petshop` is the shape to copy:

```yaml
migrate:
  image: ghcr.io/donatlabs/donat:${ENGINE_TAG}
  entrypoint: ["/bin/sh", "-c"]
  command:
    - >
      donat migrate --migrations-dir /usr/share/donat/migrations &&
      donat migrate --migrations-dir /app-migrations
  volumes:
    - ./migrations:/app-migrations:ro
```

`/usr/share/donat/migrations` is **inside the image**, beside the
binary that needs it. Nothing to vendor, nothing to mount, and no way for the
schema to disagree with the engine applying it — pull a different tag and the
migrations move with it.

The two sets keep **separate histories**: the application's in
`refinery_schema_history`, the engine's in `donat.engine_migration_history`.
The binary knows its own migrations by version and name, so an application
migration may carry any version — the same timestamp as one of the engine's
included — and either set may be applied first. A database migrated before the
histories were separated has the engine's rows copied into the engine's
history on the next `migrate`; they also stay in `refinery_schema_history`,
so an older image rolled back to still finds them, until an application
migration needs one of their versions. A
directory that mixes copies of the engine's migrations with the application's
is refused: the engine's are applied from the image's directory only.

Non-`.sql` files in a migrations directory are skipped, so the directory can
carry a README without confusing anything.

### If the application has Processes

A third step, after both migrations: a `migrate` that also reads the metadata
and deploys the Process revisions for each source.

```yaml
deploy:
  image: ghcr.io/donatlabs/donat:${ENGINE_TAG}
  command: ["migrate", "--migrations-dir", "/usr/share/donat/migrations",
            "--metadata-dir", "/metadata", "--source", "default"]
```

Skip it and the engine boots into `revision ... is not deployed as active` and
retries forever. This step reads the metadata, so every connector's
configuration has to resolve here too — an unset credential fails the deploy
rather than the first request that needs it.

## What belongs in a migration

Everything that binds **every** writer:

- tables, columns, types, defaults
- primary and foreign keys
- unique constraints — including the ones a command relies on for correctness
- `CHECK` constraints that are true of the domain, not of one role
- indexes, including the ones the row filters will need

What does **not** belong: anything role-shaped. Table visibility, per-role row
filters, column sets, presets and value validators are metadata. See
`donat-tables-and-permissions`.

**A quantity a metric adds up is a column.** A cube (`cubes.yaml`, see
`donat-api-surfaces`) holds no SQL: a measure aggregates one column. When the
number is made of several — revenue of a line is quantity times unit price —
declare the product here and let the measure `sum` it:

```sql
ALTER TABLE order_item
    ADD COLUMN line_total numeric(12, 2)
        GENERATED ALWAYS AS (quantity * unit_price) STORED;
```

It cannot disagree with the columns it is computed from, no writer can set it,
and every other reader of the table gets the same definition. A value that
needs another table is a view, tracked like a table.

A cube's time dimension over a `timestamptz` column counts days in a declared
zone, so a date range on it filters `created_at AT TIME ZONE '<zone>'`, not
`created_at`. If such ranges are run over a large table, the index that serves
them is on that expression:

```sql
CREATE INDEX orders_created_at_utc ON orders ((created_at AT TIME ZONE 'UTC'));
```

It serves a role whose select filter is `{}`. For a role with a row filter,
or any role under `tenancy.yaml`, the engine applies the filter first and the
range after it, because a zoned conversion can fail on a row the role may not
see; no index serves that range. Keep such a role's rows few, or give the cube
a `date` column (a generated one will do): its ranges are compared on the
column itself and use a plain index.

## Constraints a command depends on

A command's guard runs inside its transaction, but a guard is not a lock. When
two concurrent callers may both pass the same guard, the database has to be the
one that refuses.

The grooming booking is the worked example: `reserve_grooming_slot` asserts the
hold deadline is valid, then inserts a row carrying `slot_key`. Two concurrent
holds on the same slot both pass the assertion — what stops the second is a
unique constraint on `slot_key`:

```sql
-- migrations/V…__create_grooming_booking.sql
CREATE TABLE public.grooming_booking (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    customer_id         text        NOT NULL,
    service_resource_id uuid        NOT NULL,
    slot_key            text        NOT NULL,
    starts_at           timestamptz NOT NULL,
    hold_expires_at     timestamptz NOT NULL,
    status              text        NOT NULL,
    CONSTRAINT grooming_booking_slot_key_key UNIQUE (slot_key)
);
```

Write the constraint the command needs **in the same change** as the command.
A command whose correctness rests on a constraint that is not there is a race
waiting for load.

## Nullability is a decision, not a default

Whether a column is `NOT NULL` is felt far beyond the database: the rule
profile that validators and command guards compile against refuses to read a
nullable value. A nullable column forces every expression touching it to say
what it means about the null — `not_null:` or `when_present:` — and forgetting
is a deploy error.

So `NOT NULL` where the domain says the value is always there. Nullable only
where absence is genuinely meaningful, and then expect the extra line in the
validator. See `donat-validators`.

## `on_conflict` needs a named constraint

GraphQL upserts name the constraint by its database identity:

```graphql
insert_cart_line(
  objects: [{cart_id: 1, variant_id: 1, quantity: 1}],
  on_conflict: {constraint: cart_line_cart_id_variant_id_key, update_columns: [quantity]}
) { returning { cart_id variant_id quantity } }
```

`cart_line_cart_id_variant_id_key` is a real constraint name from the
migration. Name unique constraints deliberately — they become part of the API
the moment a client upserts through them, and renaming one is a breaking change.

## Where `tenancy.yaml` exists, a constraint is a tenancy decision

Two things change in a migration once the deployment is tenanted, and both are
easy to write correctly for one store and wrongly for two.

**A new table needs the tenant key**, or a declared exemption. Forgetting stops
the boot, which is the point — but it stops it after you have written the
table, so decide while writing it.

**A `UNIQUE` over a value somebody chose** — a slug, a code, an external id —
almost always wants `(tenant_id, …)`. Global uniqueness means the first store
to use a name takes it from every other, and the refusal names the constraint,
so it also reports that somebody else holds it. A `UNIQUE` over a value the
database issued is already unique across stores and stays as it is.

The trap is the second order: once a column is unique only per tenant, every
unique index *elsewhere* over that column has to carry the tenant too. `donat
validate` cannot see this — it reads columns, not the reach of an index. See
`donat-multitenancy` for the query that finds them.

## Deploy order

```sh
donat migrate  --migrations-dir migrations    # apply pending DDL
donat validate --metadata-dir metadata        # check metadata against the schema
donat serve
```

When the application has Process metadata, deploy each selected Postgres source
explicitly — a second `migrate` step deploys the Process revisions. A running
instance keeps the revision it started under, so deploying a new one does not
rewrite history mid-flight.

Never reverse `migrate` and `validate`. `validate` checks metadata against the
schema as it actually is; running it first checks against the old one and
passes for the wrong reason.

## Files to read

- [`examples/petshop-rest/migrations/`](https://github.com/donatlabs/donat/tree/main/examples/petshop-rest/migrations)
  — five small, readable files covering category, pet, customer, orders and
  order_item. Start here.
- [`examples/petshop/migrations/`](https://github.com/donatlabs/donat/tree/main/examples/petshop/migrations)
  — the full store, including the constraints its commands rely on.
- [`migrations/README.md`](https://github.com/donatlabs/donat/blob/main/migrations/README.md)
  — the naming convention and the timestamp-versus-counter reasoning.
