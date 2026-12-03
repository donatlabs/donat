---
type: decision
status: accepted
date: 2026-12-03
features:
  - "[[api-surfaces]]"
---

# The engine tells a person what waits for them, through a channel they bound, and a message is a link

## Context

A supervised call waits for a second person
([[019-a-supervised-call-waits-for-a-second-person-and-runs-once-as-the-person-who-asked]]),
and nobody is told. The first team to run donat for an owner and their staff
wrote a Telegram bot of its own to say "a call is waiting for you", "your call
was approved", "a process failed". Nothing in the engine emits any of these:
no row, no `NOTIFY`, no hook is written when an approval is requested or
decided, when a process instance is set `failed`, or when an agent reports a
question it could not answer
([[036-an-agent-reports-a-question-it-could-not-answer-and-the-engine-keeps-it-for-the-owners]]).

The engine already reaches Telegram, Slack, Teams and mail providers as
connectors, with credentials resolved at deploy time and sends whose
repetition semantics are declared (declarative-saas/063). A provider's
verified webhook delivery has nowhere to go unless a Process waits for it
(declarative-saas/053).

Two constraints bound the design. A role comes from a verified token or an
authentication hook and from nothing else (013, 014). And a message sent to a
chat leaves the deployment for a third party's servers.

Spec: `specs/023-notifications.md`.

## Decision

**Which event, to whom, through which connector is declared** in
`notifications.yaml`: named channels over connector instances, and rules
`on` one of four engine events, `to` a recipient set that fits the event
(`deciders`, `requester`, `readers`, or roles), `via` channels. Validation
refuses what does not fit, by name, at `validate` and at boot.

**A person is reached only on an address they bound themselves.** Binding is a
one-time code shown to a signed-in person in the panel and returned to the
engine by the channel itself (`/start <code>` to the bot, a code mailed to
the address). The binding records the subject, role and tenant of the session
that asked for the code. No address is ever in metadata, and recipients are
bindings whose role the rule admits and whose tenant is the event's.

**A message is a notice and a link, never the content and never a decision.**
It names the event and who it concerns, and links to the item in the panel;
it never carries a call's arguments, a rejection reason, a process's input or
a question's text. A button in a chat opens the panel, where the person
decides signed in under their own role. Deciding in the chat would make a
chat account a way to act as a person — a new way to establish a role — and
is not done (the owner's choice, 2026-12-03).

**Recorded with the event, sent after it.** One delivery row per recipient and
channel is written in the transaction that makes the event true, and a
drainable loop sends it through the connector registry. A send whose outcome
is ambiguous is not repeated (`unknown`); a refused one is retried a bounded
number of times. Deliveries are kept 30 days and are read through a tool and
the panel without addresses.

**A verified delivery to a notification channel's instance has somewhere to
go**: a `/start <code>` message is matched against pending codes and binds.
Every other verified delivery on that instance is still answered as today.

## Alternatives

| Option | Why Not |
|--------|---------|
| Decide with a button in the chat, as the bound person | A chat account would establish a role; the authentication rule admits only a verified token or a hook. Revisit only with an ADR that changes 013/014. |
| Put the call's arguments in the message so the person can decide from the chat | The arguments leave the deployment for the chat provider, and a message is not redacted by a role the way a panel read is. |
| Addresses (chat ids, emails) in `notifications.yaml` | A file in a repository becomes a list of people's contacts; a person could not stop being messaged without a deploy. |
| Let an application write its own notifications as a Process calling a connector | That is how an application tells its customers, and still works. It cannot see engine events — approvals, failed instances, unanswered questions — without the engine emitting them, and every deployment would rebuild the same recipient logic. |
| Emit `NOTIFY` and let something outside send | Lost on a disconnect, and the something outside is the service this removes. |
| Send in the request that made the event | A slow provider would slow the call, and a send would happen for an event whose transaction later rolled back. |

## Consequences

- A deployment that supervises its agents tells its deciders, with one file
  and a bot token. The team's own bot for approvals and alerts can go; a bot
  that converses with an agent is still theirs.
- Four engine events now write a delivery row in their transaction where a
  `notifications.yaml` rule applies; none is written otherwise.
- `donat.notification_binding`, `donat.notification_code` and
  `donat.notification_delivery` are engine tables, read only through tools
  and erased with the person.
- Each further channel kind (Slack, Teams, WhatsApp, Google Chat, Matrix, SMTP
  beyond the first) is a module's send operation plus its way of binding an
  address — no change to the rules.
