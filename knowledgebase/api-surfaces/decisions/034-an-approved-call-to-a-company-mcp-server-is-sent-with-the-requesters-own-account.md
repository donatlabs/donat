---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[api-surfaces]]"
---

# An approved call to a company MCP server is sent with the requester's own account

## Context

[[028-a-companys-mcp-server-is-published-tool-by-tool-and-called-with-a-credential-that-is-never-the-session]]
let an upstream tool wait for a second person (`approval: { by }`), and let
an upstream be called with each person's own OAuth2 account (`holder:
person`). Load refused the pair: an approved call is sent after the
approval, by no live session, so there seemed to be "no account to send it
with". [[033-a-person-connects-their-own-account-at-a-company-mcp-server-and-nobody-elses]]
made per-person accounts something everybody has, which made the refusal the
one thing between "each person files Jira issues with their own account" and
"a manager approves an issue before it is filed".

There is an account to send it with. A supervised call already runs as the
person who asked, from the verified session the engine kept when they asked
([[019-a-supervised-call-waits-for-a-second-person-and-runs-once-as-the-person-who-asked]]).
The same holds for a call to a company MCP server.

## Decision

**Whose account.** An approved call is the requester's call. It is sent
with the requester's own account: the holder is the person the upstream's
`person:` variable names in the requester's tenant, read from the session the
request was kept with. The engine resolves it exactly as a live call does,
through the same function (`person_holder`), with the tenant spelled through
the registry. It is never the approver's account. The approver needs no
account at the server, and having one changes nothing.

**No new column for the holder.** The kept session is the whole verified
session except the six role selectors (019), and load refuses a `person:`
that names a role or the tenancy variable (028). So the person variable and
the tenant claim are always in `session_json`, even when `person:` is not the
approvals subject. A merged repeat of the same call carries the person's
latest session, as 019 decided.

**`holder: deployment` may wait too.** It was refused for the same mistaken
reason, and it has no reason of its own. A call made with the deployment's
OAuth2 account is the `header` credential's case with a refresh: the account
is the same whoever asked, the token is refreshed on use by the one refresh
path, and nothing about it needs a session.

**What a dispatch comes to.** The Phase mapping of 028 is unchanged, with one
addition for a person's account:
- No credential for the requester (never connected, removed, refused when
  refreshed, the session names nobody): nothing was sent.
- The server refuses the requester's token with a 401, it is refreshed once
  and replayed once (a 401 means not processed), and refused again: nothing
  was made.

In both cases the request goes back to waiting. Its decision fields are
cleared, and the new nullable `not_made` column says why. The requester sees
it beside the request in `list_my_calls`:

``"`jira_file` was approved and not sent: your account at `jira` is not connected; connect it at <url>. It waits for approval again."``

Without `connect: person`, the sentence names the operator's `--holder`
command instead. The approver is told:

``"call `<id>` was not sent: `ana`'s account at `jira` is not connected; it waits again."``

or, after a refused replay:

``"call `<id>` was not made: `jira` refused `ana`'s account, even after it was renewed; it waits again."``

Once the person connects, the next approval sends the call. Approving again
clears `not_made`. Every other outcome is as before:
- A 403 is the account refused this call, recorded `failed`.
- Anything after sending without an answer stays `dispatched`, never sent
  again.
- At most once still holds.

The generic "not sent" outcome (a server that could not be reached, a busy
replica, a deployment credential missing) now also writes `not_made`, with
code `not-sent`. A requester could not see before why an approved call of
theirs was waiting again.

## Alternatives

| Option | Why Not |
|--------|---------|
| Keep refusing `approval` on an OAuth2 upstream | The account is in the kept session; the refusal blocked the commonest case, a manager approving an issue filed with the employee's own account |
| Send with the approver's account | The call would be made as somebody who did not ask: the issue filed in the manager's name, with the manager's rights at the server — what 019 refused for data |
| A new `holder` column written at keep time | Duplicates what `session_json` already holds verbatim, and the two could disagree after a merged repeat |
| Record `failed` when the requester's account is not connected | Closes a request whose only defect is fixable by the person, who would have to ask, and wait for a decision, again |
| Refuse to keep the call when the requester has not connected | The person may connect while it waits; the approval is the moment the account is needed |
| Write the reason into `error` on a waiting row | `error` means failed (`approval_request_outcome_check`); a client reading it would treat a waiting call as refused |

## Consequences

"Each person files issues with their own Jira account, and a manager approves
each one first" is two lines of `mcp.yaml`. A per-person upstream's approved
call may make the approver read "not connected" more than once for the same
request, until its person connects. That is the cost of not closing it.
`not_made` is shown to the requester only, and only while the request waits.
A rejection or an expiry since hides it. `list_pending_calls` does not show
it to the approver yet, and neither does the panel's Approvals screen. The
migration `V20261130170000__donat_approval_request_not_made.sql` adds one
nullable column. A supervised deployment whose database lacks it is refused
by `donat validate` and at boot, naming `donat migrate`, as the `reason`
column was. Conformance: `mcp_gateway_approval_person`.
