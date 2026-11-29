---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A password somebody else knows is changed before it is used

Extends [[decisions/014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token]].
The behaviour, and the functions recorded as PORT-2026-021, follow the
reference in register entry `LITELLM-AUTH`.

## Context

014 checked a new password for length and nothing else, and said why:
composition rules make passwords predictable rather than strong. Two gaps
remained. A password set from the command line (`donat auth set-password`) is
known to the operator who typed it, and stayed valid for as long as nobody
changed it. And nothing stopped somebody choosing — or keeping — a password
that is already in a public breach list, which is the password an attacker
tries first.

## Decision

**A password somebody else knows must be changed before the session is good
for anything.** `donat auth set-password` marks the row
(`password_must_change`), unless the operator passes `--no-change-required`
(a stand that sets its own operator's password from `.env` is the case for
it). Signing in with such a password answers `200` and a session, with
`"password_change_required": true`; that session carries a `password_change`
claim and is refused everywhere except changing the password
(`POST /auth/password`), reporting the session (`GET /auth/session`, which
says the same) and signing out. Changing the password, accepting an invitation
or a recovery link clears the mark. A single sign-on session never carries it.

**Composition rules exist, where a deployment names them.**
`DONAT_AUTH_PASSWORD_REQUIRE` lists any of `uppercase`, `lowercase`, `digit`,
`special`. Unset, the rule is still 014's: length only. The classes are
Unicode-aware — a letter of any script is a letter, so an accented letter is
not the required special character.

**Breached passwords are refused, where a deployment turns screening on.**
`DONAT_AUTH_PASSWORD_BREACH_CHECK=true` screens every password chosen over
HTTP (signup, invitation, recovery, change) against a k-anonymity range API:
the first five hex characters of the password's SHA-1 leave the engine,
nothing else; `DONAT_AUTH_PASSWORD_BREACH_API` points it elsewhere (https or
loopback). A found password is refused with `breached_password`. At sign-in
the password is screened again at most once a day, and one found breached
marks the row as above. Screening fails open: a lookup that cannot be made
refuses nobody and fails no sign-in — and is noted like one that was made, so
while the service is down each person waits on it once a day, not at every
sign-in.

**A new password differs from the current one.** Changing a password into
itself is refused (`same_password`), for every session: for the restricted
one it would clear the mark and keep the password the operator knows.

## Alternatives

| Option | Why Not |
|--------|---------|
| Composition rules on by default (the reference's default) | Contradicts 014's reasoning and breaks every deployment whose people chose long lower-case passphrases. A deployment that must satisfy a policy names it. |
| Screening on by default (the reference's default) | The engine would call a third party on every password chosen, unasked. It is one variable for a deployment that wants it. |
| Fail closed when the screening service is down | A third party's outage would stop every signup and password change. |
| Refuse the sign-in outright when a change is required | Leaves the person with no way to change it; the restricted session is the way through. |
| Let the operator's password stand | It is a password two people know. |

## Consequences

An operator can hand somebody a first password without it staying theirs, and
a deployment can meet a "no breached passwords" or a composition policy with a
variable each. The panel needs a screen that sends a restricted session
straight to changing its password.

What we pay: every stand that sets a password from the command line has to
say `--no-change-required` or go through the change once; screening, where
on, adds a request to a third party per password chosen and per day of
sign-ins.
