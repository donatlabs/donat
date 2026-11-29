---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A masked column is computed in the database, and is never a filter

## Context

A column was either selectable by a role or not. A support clerk who must
confirm "the card ending 1234" either saw the whole number or nothing, and the
only way to show part of it was a view or a computed field per column:
something a developer writes.

## Decision

**Declaration.** A select permission names the columns its role reads masked:
`masks: { card_number: last4, email: email_domain }`, beside `columns`.

**The masks:**
- `last4`: `••••1234`, or `••••` for a value of four characters or fewer;
- `email_domain`: `•••@example.com`;
- `hash`: a SHA-256 hex digest, so equal values compare equal;
- `redact`: `[redacted]`.

NULL stays NULL.

**Computed by Postgres** in the one statement
(`donat_sqlgen::masked_expr`), so the raw value never leaves the database.
A mask is refused at load on a non-Postgres source, or on a column the
permission does not grant.

**Never a filter.** A role that reads a column masked can neither filter,
sort, pick distinct, count by, nor aggregate by it. Each of those would give
the value back one comparison at a time: `_like 'R%'`, an ordering, a `max`.
The column leaves that role's `bool_exp`, `order_by` and `select_column` types,
and the planner refuses it there (`TableCtx::column_raw_allowed`). Every
surface that plans through GraphQL inherits this: REST endpoints, MCP table
tools, saved queries, cubes.

**Inherited roles.** A role inheriting several permissions reads a column
masked only when every permission that grants it masks it; one plain grant
reads it plainly. That is the same union rule columns already follow.

## Alternatives

- **Masking in the engine after the query:** the raw value crosses the wire
  and sits in memory. It also breaks one statement per operation.
- **Allowing filters on a masked column:** turns the mask into a guessing
  game the caller wins.
- **Changing the column's GraphQL type to `String` for every mask:** a mask
  of a non-text column is a later decision. `validate` is where a type check
  belongs, and the masks today are text masks.

## Consequences

- A masked column of a non-text type answers a string in a field the schema
  types otherwise. Mask text columns.
- `count(columns:)` and `distinct_on` lose the column for that role.
- The v1 query API does not return it at all, rather than masked.
- Free-text PII detection (an analyzer service) is a separate decision.
