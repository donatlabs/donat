---
type: decision
status: accepted
date: 2026-11-28
features:
  - "[[multi-backend]]"
---

# The bundled SQLite is held at 3.54.0 until the dialect stops relying on a subquery's JSON subtype

## Context

RUSTSEC-2026-0459 (CVE-2026-119375) is in the SQLite that `rusqlite`'s
`bundled` feature compiles into the binary: every `libsqlite3-sys` before
0.39.0 carries a SQLite older than 3.54.0. The workspace was on `rusqlite`
0.32 (`libsqlite3-sys` 0.30.1, SQLite 3.46.0), and `cargo audit --deny
warnings` is a CI gate, so the driver had to move.

Moving it to the newest release, `rusqlite` 0.43 (`libsqlite3-sys` 0.40.0,
SQLite 3.54.1), compiled without a source change and broke the SQLite backend:
five of the six SQLite tests in `crates/server/tests/it` failed, each with a
list arriving as a string —
`{"data":{"author":"[{\"id\":1,\"name\":\"Alice\"}, ...]"}}`.

The cause is in SQLite, not in the driver. Measured with the three bundled
versions on one statement:

| `libsqlite3-sys` | SQLite | `SELECT json_object('a', (SELECT json_array(1, 2)))` |
|---|---|---|
| 0.30.1 | 3.46.0 | `{"a":[1,2]}` |
| 0.39.0 | 3.54.0 | `{"a":[1,2]}` |
| 0.39.1, 0.40.0 | 3.54.1 | `{"a":"[1,2]"}` |

From 3.54.1 a JSON value that comes out of a scalar subquery has lost its JSON
subtype by the time the enclosing function receives it, so it is embedded as
text. The SQLite dialect (`crates/backend/src/dialect.rs`) assembles every
list and every relationship as exactly such a subquery inside `json_object`.
Wrapping the subquery in `json(..)` restores the old answer on both versions.
Whether 3.54.1's behaviour is intended upstream was not established here.

## Decision

`rusqlite` moves to 0.41, the first release that accepts a fixed
`libsqlite3-sys`, and `libsqlite3-sys` is pinned to `=0.39.0` — the one
release that both carries the fix and still answers as the dialect expects.
The pin is a direct dependency of `donat-catalog` with the reason beside it;
one member naming it is enough, because the workspace resolves a single
`libsqlite3-sys`.

The engine's behaviour is unchanged: no SQL the dialect generates and no
expected value in any test moved.

## Alternatives

| Option | Why Not |
|--------|---------|
| `rusqlite` 0.43 and wrap the dialect's subqueries in `json(..)` | The right end state, and what releases this pin. It rewrites the SQL of every SQLite query, so it is an engine change with its own failing case, snapshot review and backend-matrix run, not part of closing an advisory. |
| Stay on 0.32 and excuse the advisory | An upgrade exists, which is the first thing `.cargo/audit.toml` forbids excusing. |
| Hold 0.39.0 in `Cargo.lock` only | The next `cargo update` moves it to 0.39.1 and the reason is written nowhere. The tests would catch it; the person running the update would not know why. |

## Consequences

The advisory is closed with nothing excused, and the SQLite backend answers as
it did. What we pay is a SQLite that no longer takes patch releases: anything
fixed upstream after 3.54.0 arrives only when the dialect change lands, and an
advisory patched only from `libsqlite3-sys` 0.39.1 onward would force that
change the same day. The tests that failed under 3.54.1 are the guard on the
pin — moving it without the dialect change turns them red again.
