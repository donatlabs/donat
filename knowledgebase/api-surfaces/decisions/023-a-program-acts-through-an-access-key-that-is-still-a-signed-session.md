---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A program acts through an access key that is still a signed session

Extends [[decisions/014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token]],
[[decisions/020-a-connected-application-is-a-row-the-person-can-end]] and
[[decisions/022-a-device-without-a-browser-is-connected-with-a-code]]. The
behaviour — expiry, rotation with a grace period, revocation, keys for service
accounts — follows the virtual keys of the reference in register entry
`LITELLM-AUTH`; no code was translated.

## Context

018 and 022 connect an application that a person sits in front of, once.
Unattended programs — a script on a schedule, a CI job, an agent with no
person behind it — had only a token copied out of a browser, which ends with
the browser's session, or a token from another issuer, which needs another
system. The reference answers this with opaque keys stored hashed and checked
by lookup. That shape is not open to this engine: a role is established by a
verified JWT or an authentication hook and by nothing else (CLAUDE.md, ADR 013
and 014). An opaque key would be a third thing.

## Decision

**An access key is a session the engine signed.** Same key, same issuer, same
verifier as every session, for one user row and the role it held, with a
`key_id` claim naming a row in `donat.auth_key`. Its `exp` is the row's
expiry. On every request it is checked like any session against the person's
row, and also against its own row: present, not revoked (or still inside a
rotation's grace period), not expired, and its role still declared — the
answer remembered a few seconds per replica, like a person's standing.

**A key outlives nothing the person ended.** Issuing or rotating one checks
the asking session again against the person's row as it is read for the key —
not only against what the replica remembered a few seconds ago — and the key
is written by a statement that locks the row and finds the session still
standing. Without both, a cookie whose session was ended on another replica
could, inside that memory, be turned into a key with a fresh issue time. A
replica that revokes or rotates a key forgets it under the id its claim
carries, however the request spelled it, and a lookup already under way when
it forgot does not bring the old answer back.

**A key is never the person.** Like an application's session it cannot do
what only the person at their own browser may: issue, list, rotate or revoke
keys, approve an application or a device, list or end connections, sign out
everywhere, change the password.

**Two ways to issue one, neither a management API over other people.** A
person issues keys for themselves from their own browser
(`POST /auth/keys`, `GET`, `DELETE /auth/keys/{id}`,
`POST /auth/keys/{id}/rotate`); the value is shown once and never stored.
An operator issues a key for a service account at deploy time
(`donat auth key --email … --name …`, `donat auth revoke-key`), where a
service account is a user row with a role and no password — what
`donat auth user` already creates. A key lives 1–365 days (90 by default);
rotation issues a new one and lets the old one work for a grace period of up
to seven days.

**A key ends with its person.** The trigger that ends a person's connections
when their row changes — blocked, another role or tenant, sessions ended by a
password change or "sign out everywhere" — ends their keys too.

## Alternatives

| Option | Why Not |
|--------|---------|
| Opaque random keys stored hashed (the reference) | A third way to establish a role beside a verified JWT and a hook, which the blocking rule forbids. |
| Long-lived ordinary sessions | No way to list, name, rotate or revoke one without revoking every session of the person. |
| An HTTP API for an operator to issue keys for anyone | A management API over users. Service-account keys are issued at deploy time, as the first users are. |
| Keys that survive a password change | A password change is how a person ends what they no longer trust; a key that outlived it would be the one thing it did not end. |

## Consequences

A deployment can give a CI job or an unattended agent exactly one declared
role, name it, see when it was last used, rotate it without downtime and end
it, all through declarations and the ordinary permissions of that role.

What we pay: a lookup per key per few seconds per replica, a revocation from
the command line that takes up to those few seconds to reach a replica that
just checked the key, and every key of a person lost when they change their
password or sign out everywhere — the price of that being the way to end
everything.
