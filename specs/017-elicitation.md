# 017 — Asking the person: elicitation for approvals

Status: first slice implemented (approval confirmation). Clarification of a
missing argument and URL mode are later slices (§5).

## 1. Goal

Today a supervised call answers the agent with "waits as request …", and the
agent tells the person afterwards. The person learns that their agent sent a
sale to a manager only once it is done, and the manager learns nothing about
why. MCP revision 2026-07-28 lets a server answer a `tools/call` with
`InputRequiredResult`. The client then asks its user a question in its own
interface and retries the call with the answer (MRTR). The question reaches
the person directly; the model cannot answer it for them.

The engine uses this for one thing first. Before a call that needs approval is
kept, the person confirms it and may say why. The approver sees the reason.

## 2. Protocol (spec 015 §4.10, MRTR, client/elicitation)

- **Only modern requests** (2026-07-28) whose
  `_meta["io.modelcontextprotocol/clientCapabilities"].elicitation` declares
  form mode are asked. An empty `elicitation: {}` counts as form mode, as the
  revision says. Legacy requests, modern requests without form mode, and
  url-only clients are answered exactly as before. The revision forbids an
  `elicitation/create` the client did not declare.
- **The engine issues no `requestState`.** The retried call carries the call
  itself and `inputResponses`, and the engine rebuilds everything from them. A
  `requestState` is still refused (spec 015).
- The question:

  ```json
  { "resultType": "input_required",
    "inputRequests": { "approval": {
      "method": "elicitation/create",
      "params": { "mode": "form",
        "message": "Your agent asks to call sell_pet_tool with {\"id\":2,\"price\":420}. It needs approval by manager, because the pet is sold at 400 dollars or more. Send it to them for a decision?",
        "requestedSchema": { "type": "object", "properties": {
          "reason": { "type": "string", "title": "Reason",
                      "description": "Why you ask, shown to whoever decides. Optional.",
                      "maxLength": 500 } } } } } } }
  ```

  The arguments are shown compact. A long call is cut at 600 bytes, and the
  cut says so and names every argument. Nothing sensitive is requested: the
  revision forbids secrets in form mode.
- **The answer**, `inputResponses.approval`:
  - `accept`: the request is kept, with `content.reason` once it is trimmed;
    blank means none.
  - `decline` or `cancel`: nothing is kept, and the result is `isError: false`
    with `structuredContent.approval = {"status":"not_sent","by":[…]}` and
    the sentence "This call was not made, and nothing was sent for approval:
    the user declined. Do not ask again unless the user asks you to."
  - A reason the engine cannot keep (over 500 characters, not text, or a
    control or hidden character other than a line break or a tab; `\r\n` is
    a line break): the question is asked again, led by the sentence saying
    why. This follows the revision's "respond with a new
    InputRequiredResult".
  - Any other shape: asked again.
- **Order.** The question comes after every check that could refuse the
  call: the condition, the person, the tenant, the plan, the argument ceiling
  and the session ceiling. It is asked only when the call would wait as a new
  request: not when the same call waits already (the answer is that
  request), and not when keeping it would be refused (a tenant not served, a
  person at the ceiling of waiting calls). Nobody confirms a call that could
  not have waited, and a call the condition does not hold for is never asked
  about.
- **What the reason is.** The engine issues no `requestState`, so it cannot
  tell a person's answer from one their client wrote. A client that answers
  for its user, or anything holding the person's token, can send
  `inputResponses`. The reason is therefore shown to the approver as data,
  and `list_pending_calls` says so beside `arguments`. Approval still needs a
  second person; what elicitation adds is that a current client asks its
  user.
- Answers the engine did not ask for are ignored ("SHOULD ignore").

## 3. Storage

`migrations/V20261130120000__donat_approval_request_reason.sql` adds a
nullable `reason text` to `donat.approval_request`, checked to be non-empty
and at most 500 characters (what the form's `maxLength` counts). The keep statement takes it as its last parameter. A
request for a call that already waits keeps the reason it was first asked
with. `validate` and boot refuse a source whose table lacks the column and
name the migrate command.

`list_pending_calls` and `list_my_calls` return `reason` **only when there is
one**, so every existing answer stays byte-identical.

## 4. Panel

The Approvals screen shows "Reason: …" under the call's arguments: in the
approver's inbox (table and phone list) and in the requester's own timeline.

## 5. Later slices

- **Clarification — implemented (slice 2).** A published saved query called
  without a required variable (non-null, no default) asks the person for it,
  under the key `arguments`, in a form built from the variable's type
  (`string`, `integer`, `number`, `boolean`) and the tool's own argument
  description. Accepted, the call is made with the person's values; a value of
  the wrong type, or none, is asked again with the reason; declined, nothing
  is called and the agent is told not to retry unasked. Two limits, both
  decided here:
  - **No supervised tool is asked.** A call that needs approval may also ask
    its person to confirm. Two questions in a row would need the first answer
    carried into the second round, and the engine issues no `requestState`;
    a client is not obliged to resend an earlier answer. So a supervised
    tool's missing argument stays GraphQL's refusal, as it was.
  - **Only what a form holds is asked.** A list or an input object is never
    asked for; a call missing one is refused as before, and so is a call
    missing several variables when any of them is one a form cannot hold.
- **URL mode** for a connector credential, per person. This needs per-person
  OAuth in the gateway first.
- Asking the approver: deciding stays a tool call or the panel.

## 6. Tests

- conformance `mcp_supervision::a_client_that_can_ask_has_the_person_confirm_before_a_request_is_kept`:
  the question's exact shape, decline keeps nothing, an unkeepable reason is
  asked again, accept keeps the reason, the reason is shown to the approver
  and the requester, accept with no reason keeps none, and a call under the
  threshold is not asked about.
- conformance `mcp_supervision::a_client_that_cannot_ask_is_answered_as_before`:
  no capability, url-only and legacy clients; an unrequested answer is
  ignored.
- unit: capability parsing (`{}` is form), `answer`, `ask_form`, the
  task-local scope, the missing-column refusal; the reviewed insta snapshots
  of the keep and list statements.
