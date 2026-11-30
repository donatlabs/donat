---
name: donat-tables-and-permissions
description: Use when declaring a table to donat, granting a role access, writing a row filter or check, or debugging why rows are invisible or a write is refused.
---

# Tables and permissions

A table in the database is invisible until it is declared here. Once it is
declared with a permission, the GraphQL, REST and MCP surfaces for it exist —
you do not write resolvers, endpoints or tools.

One file per table, `databases/default/tables/public_<table>.yaml`, listed in
`tables.yaml`.

## The shape of a table file

```yaml
table:
  name: cart_line
  schema: public

object_relationships:            # many-to-one, via a local foreign key
  - name: cart
    using:
      foreign_key_constraint_on: cart_id
  - name: variant
    using:
      foreign_key_constraint_on: variant_id

array_relationships:             # one-to-many, via a foreign key on the other side
  - name: orders
    using:
      foreign_key_constraint_on:
        column: customer_id
        table:
          name: orders
          schema: public

select_permissions:   [...]
insert_permissions:   [...]
update_permissions:   [...]
delete_permissions:   [...]
```

Relationships are not decoration. They are the vocabulary permissions are
written in — a cart line is the caller's because *its cart* belongs to the
caller, and that sentence is only expressible if `cart` is a declared
relationship.

## filter versus check

This is the distinction to get right first.

| Key | Question | Applies to |
|---|---|---|
| `filter` | **Which existing rows may this role touch?** | select, update, delete |
| `check` | **Is the row it is writing allowed to exist?** | insert, update |

An update needs both, and they are usually different: `filter` says which row
may be edited, `check` says what it may be edited *into*. A cart line may be
edited while its cart is open (`filter`), and only into a variant that is
active and published (`check`).

```yaml
update_permissions:
  - role: customer
    permission:
      columns: [variant_id, quantity]
      filter:
        _and:
          - cart: { customer_id: { _eq: X-Donat-User-Id } }
          - cart: { status: { _eq: cart_open } }
      check:
        _and:
          - cart: { customer_id: { _eq: X-Donat-User-Id } }
          - cart: { status: { _eq: cart_open } }
          - variant: { active: { _eq: true } }
          - variant: { product: { status: { _eq: published } } }
```

`filter: {}` means every row. That is a real grant — write it only where you
mean it, as `public_customer.yaml` does for the `support` role.

## Session variables

A session variable is written where a literal would go, spelled as its header
name in canonical form:

```yaml
filter:
  customer_id:
    _eq: X-Donat-User-Id
```

`X-Donat-User-Id` is the caller's identity, established by the JWT or asserted
by the authentication hook. There is no other way to reach the caller from a
permission, and no way for a client to influence it.

Predicates traverse relationships to any depth: `cart: { customer_id: ... }`,
`variant: { product: { status: ... } }`. The engine folds them into the same
statement — a nested predicate is not a second query.

## Predicates over an unrelated table: `_exists`

When the rule depends on a table that has no foreign key to this one, use
`_exists` with an explicit table and a `_where`:

```yaml
check:
  _exists:
    _table: user
    _where:
      id: X-Donat-User-Id
      is_admin: true
```

Inside `_where`, `["$", "<column>"]` refers back to a column of the row being
checked, so the subquery can be correlated to the row rather than merely
existential:

```yaml
filter:
  _exists:
    _table: entitlement
    _where:
      _and:
        - customer_id: { _eq: X-Donat-User-Id }
        - product_id:  { _ceq: ["$", "product_id"] }
```

This covers the "validate against a custom select" case: the predicate reaches
any table in the source, correlated to the current row, and stays inside one
statement.

## Columns and presets

`columns` is the mask — the list of columns this role may read (select) or
write (insert/update). `columns: "*"` grants all of them and inherits new ones
automatically, which is convenient and is also how a column added tomorrow
leaks. Prefer an explicit list on anything sensitive.

`set` presets a column server-side and removes it from the caller's control:

```yaml
insert_permissions:
  - role: customer
    permission:
      check:
        _and:
          - customer_id: { _eq: X-Donat-User-Id }
          - status:      { _eq: cart_open }
      set:
        customer_id: X-Donat-User-Id
      columns: []
```

`columns: []` with a preset is the strongest shape available: the caller
supplies nothing, the engine writes the identity, and forging another
customer's cart is not expressible in the API rather than merely refused.

`allow_aggregations: true` on a select permission exposes the `_aggregate`
root. It is off by default because a count over rows you cannot read is still
an information channel.

The same flag is what lets a role use a **cube** over the table (`cubes.yaml`,
see `donat-api-surfaces`): a cube lists roles, and one without
`allow_aggregations: true` on the cube's table stops the deployment. So
setting it for a cube also gives that role `<table>_aggregate` over GraphQL —
one decision, two doors. Nothing else about the permission changes for a
cube. Its numbers are computed over the rows the `filter` admits, and a cube
cannot reach a column the role's `columns` do not list: not as a measure, not
as a dimension, not in a measure's filter, not through a relationship. There
is no aggregate-only access to a hidden column. If a role should get a total
over a column it may not read row by row, that is a decision to let it read
the column, and it is made here.

## An unbounded permission says so

`filter: {}` means two things and looks the same both times. It is what a
catalogue permission is supposed to say — every shopper sees the same listings
— and it is also exactly what a permission looks like when its author forgot
who the rows belong to. This repository shipped the second kind for months:
`vendor` read and updated every other seller's orders, and it survived review
because a deliberate `{}` and a forgotten one are the same three characters.

A deployment can require the difference to be written down:

```yaml
# metadata/permissions.yaml
unbounded_permissions: declared
```

Then every permission admitting rows it does not bound to the caller must name
a reason:

```yaml
- role: support
  permission: {columns: "*", filter: {}, unbounded: operator}
```

| Reason | Means |
|---|---|
| `catalogue` | the rows are nobody's in particular; every caller of the role is meant to see the same ones |
| `operator` | the role is a desk — support, back office, fulfilment. Seeing everyone's row is the job |
| `worker` | a fixed role a process runs as. There is no session to bound against, so a caller bound cannot be written here at all |
| `command` | a command step chooses the row, not the caller |

Nothing is injected and no query changes. What changes is that forgetting stops
looking like deciding.

**Unbounded is a question about reaching TRUE, not about being empty.**
`{status: {_eq: 'paid'}}` is non-empty and every caller still sees the same
rows, so it counts. So does `{_or: [{owner: {_eq: X-Donat-User-Id}}, {}]}` —
it names the session and admits everything, which is why the check analyses the
expression instead of grepping for `x-donat-`.

Two rules, both refusing the load rather than the request:

- An unbounded permission with no reason is refused, naming the table, the
  plane and the role — where the deployment asked for the check.
- A reason on a permission that *does* bound its caller is refused **always**.
  A stale `unbounded:` is worse than none: it tells a reviewer a bound was
  considered and declined where one is present.

`command` is checked rather than believed: it is accepted only on a
`command_*_permissions` plane, or on an ordinary plane of a table the role has
no ordinary `select_permissions` on — because a role without one never sees the
table in its schema and so gets no insert, update or delete root for it either.

The default is `unchecked`, so metadata from an existing Donat project loads
unconverted. Under tenancy, a tenant bound is deliberately **not** a caller
bound: scoping only by tenant is every seller's order in one store. See
`donat-multitenancy`.

## Value rules belong in `validate`, not here

`filter` and `check` decide *who may write which row*. What the value may
be — a ceiling, a length, a grade — is a separate list with its own per-entry
error message. See `donat-validators`.

## Roles

Roles are not declared centrally; a role exists because some permission names
it. That makes `grep -rn 'role: <name>' metadata/` the authoritative answer to
"what can this role do", and it is worth running before adding a role rather
than after.

The petshop's shape is worth copying:

| Role | Who | Can do |
|---|---|---|
| `anonymous` | unauthenticated | browse published products and active variants |
| `customer` | a logged-in shopper | own profile, addresses, cart and orders |
| `staff` | store employee | catalogue and inventory CRUD, read every order |

plus narrow worker roles — `fulfilment`, `payment_worker`, `groomer`,
`veterinary_reviewer` — that commands and processes run as. Each is an ordinary
role with its own explicit permissions. **None of them is privileged, and there
is no admin role to fall back on.**

`DONAT_GRAPHQL_UNAUTHORIZED_ROLE` names the role an unauthenticated request
runs as. If it is unset, such a request is rejected with
`x-donat-role header is required`.

## A database that already exists: `donat introspect`

When the person says "we already keep customers and orders in our
Postgres", do not retype its tables. Declare the database as a source of its
own, with its URL from an environment variable and a tables file:

```yaml
# databases/databases.yaml
- name: crm
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: APP_CRM_DATABASE_URL
  tables: "!include crm/tables/tables.yaml"
```

Then run `donat introspect --metadata-dir metadata --source crm --summary
crm.json`. It writes one file per table, with its relationships from the
foreign keys and **no permissions**, and appends the `!include` lines. A
second run writes only what is new; `--check` writes nothing and lists the
drift. Read `crm.json` (columns, keys, comments, row estimates) and propose,
in the person's words, what each role may see. Then write those permissions
and the test beside each table yourself: until you do, every role is refused.

Never write a migration for a source like this. Its schema belongs to the
company that runs it, and `donat migrate` runs against the engine's own
database only.

Grant only reads there. A source the deployment only reads needs nothing of
the engine's in its database. A write permission, a command, a process, an
event trigger or an attachment on it needs the engine's runtime schema
there, and the engine refuses to start until someone installs it. That is a
change to the company's database: propose it to the person, never make it.

## Checklist for a new table

1. Migration exists, with the constraints and indexes the filters will need.
2. Table file created and added to `tables.yaml`.
3. Relationships declared — including the ones only a permission will use.
4. For each role: `select` filter, `insert` check plus column mask, `update`
   filter *and* check, `delete` filter. Absent means denied; write only what
   the role needs.
5. Value rules as `validate` entries, each with its own message.
6. Any permission left unbounded names its reason — and if the deployment has
   not turned that on yet, say out loud which of the new permissions are
   unbounded and why.
7. `donat validate --metadata-dir metadata` green against the migrated schema.
8. A test that the *wrong* role sees nothing — a permission is only proven by
   the request it refuses.

## Showing part of a value: `masks`

When someone says "support may see the last four digits of the card, not the
number", mask the column for that role instead of hiding it:

```yaml
select_permissions:
  - role: support
    permission:
      columns: [id, customer_id, card_number, email]
      filter: {}
      masks:
        card_number: last4      # ••••1234
        email: email_domain     # •••@example.com
```

The masks are `last4`, `email_domain`, `hash` (equal values look equal) and
`redact`. Each is computed by Postgres, so the raw value never leaves the
database. The role then cannot filter, sort, `distinct_on` or aggregate by
that column, because any of them would leak the value; the column disappears
from its `where` and `order_by`. Mask only text columns, and only columns the
permission's `columns` grant: anything else is refused at load.


**Free text is not a column mask.** A note, a comment or a message may hold a
name, a phone number or an address anywhere in it; no mask can find them.
Redact it with Microsoft Presidio, an HTTP service the deployment runs,
called by two declared connectors (`/analyze`, then `/anonymize` with what
the analyzer found) in a process started when the text is written, which
stores the redacted copy in its own column. Grant the agent's role the
redacted column and never the original. `examples/support-notes` is the
whole pattern, tests included — never a script and never a redaction in the
client.

## Files to read

- [`examples/petshop/metadata/databases/default/tables/public_cart_line.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop/metadata/databases/default/tables/public_cart_line.yaml) —
  the full four-permission shape with relationship-traversing predicates
- [`examples/petshop/metadata/databases/default/tables/public_cart.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop/metadata/databases/default/tables/public_cart.yaml) —
  preset plus `columns: []`
- [`examples/petshop/metadata/databases/default/tables/public_customer.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop/metadata/databases/default/tables/public_customer.yaml) —
  column masks, a `filter: {}` grant, and a file column
- [`examples/petshop/metadata/databases/default/tables/public_category.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop/metadata/databases/default/tables/public_category.yaml) —
  all four planes with declared `unbounded:` reasons, `catalogue` and `operator`
  on the same table
- [`examples/petshop/metadata/permissions.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop/metadata/permissions.yaml) — the policy switch
- [`examples/petshop-rest/metadata/databases/default/tables/`](https://github.com/donatlabs/donat/tree/main/examples/petshop-rest/metadata/databases/default/tables) — five small
  tables, the easiest starting point
