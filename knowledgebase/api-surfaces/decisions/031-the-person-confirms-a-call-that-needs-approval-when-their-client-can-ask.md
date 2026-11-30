---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[api-surfaces]]"
---

# The person confirms a call that needs approval, when their client can ask

## Context

A supervised call (spec 014) is kept for a second person to decide, and the
agent is told afterwards. Two things are missing. Nothing shows the person
meant it: the agent decided to send a sale to the manager. And nothing tells
the manager why. MCP 2026-07-28 makes elicitation a result the client answers
by retrying the call (MRTR, `InputRequiredResult`). The question is shown by
the client to its user, outside the model's turn
([[decisions/026-mcp-is-served-in-two-eras-and-a-request-says-which]]).

## Decision

When the request is modern and its client declares form elicitation, a call
that is about to wait for approval is answered `input_required` instead. The
question shows the call, who decides and why, and asks for an optional
reason. Accepted, the request is kept with the reason, and the approver reads
it beside the call. Declined or dismissed, nothing is kept, and the agent is
told not to ask again unasked. Every refusal comes before the question, and
the engine issues no `requestState`: the retried call carries the call and
the answer, so nothing has to be verified or expired. Clients that cannot ask
get exactly today's answer. The reason is a new nullable column, returned
only when present, so existing answers stay identical. Nothing is declared.

## Alternatives

| Option | Why Not |
|--------|---------|
| A `confirm` or `reason` argument on the tool | The agent fills it in; the person's word is exactly what it cannot give |
| Ask in every case, legacy clients through a server-initiated request | The engine serves JSON only and opens no stream; legacy elicitation needs one |
| A signed `requestState` carrying the kept call | Nothing needs carrying: the retry repeats the call, and state to verify is state to get wrong (MRTR requirement 4) |
| A declaration to turn it on | Asking the person is always better when the client can; a switch is one more thing to forget |
| Ask the approver by elicitation too | The approver is another person on another client; deciding stays a tool call or the panel |

## Consequences

People using a current client confirm what their agent sends for approval,
and managers see why. A client that answers "accept" without showing the
question gives no more assurance than before. That is the client's contract,
and the request is still decided by a second person. **Slice 2 (2026-11-30):** a published saved query called without a
required variable asks the person for it the same way, under `arguments`, for
tools with no `approval:` only. Two questions in a row would need state the
engine does not issue, so a supervised tool's missing argument stays a
refusal (spec 017 §5). URL mode for credentials remains a later slice.
