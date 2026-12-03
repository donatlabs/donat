# 023 — The engine tells the people of a deployment what is waiting for them

Status: accepted (2026-12-03). ADR: `knowledgebase/api-surfaces/decisions/038-*`.

## Why

A deployment that supervises its agents
([[api-surfaces/019-a-supervised-call-waits-for-a-second-person-and-runs-once-as-the-person-who-asked]])
holds a call until a second person decides it — and today nobody is told. The
approver has to open the panel and look. The first team to run donat for an
owner and their staff built a Telegram bot of their own for exactly this:
"a call is waiting for you", "your call was approved", "a process failed".
Three more engine events have the same shape: a call decided, a process that
ended in `failed`, a question an agent could not answer
([[api-surfaces/036-an-agent-reports-a-question-it-could-not-answer-and-the-engine-keeps-it-for-the-owners]]).

The engine already talks to Telegram, Slack, Teams and mail providers as
connectors. What is missing is the layer above: which event, to whom, through
which connector — declared, so an analyst reads it and sees their requirement.

## What is declared

`notifications.yaml` at the root of the metadata directory:

```yaml
channels:
  - name: telegram                 # how the analyst refers to it below
    connector: workspace_bot       # a connector instance of a module that can notify
  - name: mail
    connector: office_mail

notify:
  - on: approval.requested         # a call is waiting for a decision
    to: deciders                   # the people approval.by admits, never the requester
    via: [telegram, mail]
  - on: approval.decided           # approved, rejected, or failed when run
    to: requester
    via: [telegram]
  - on: process.failed
    process: refund_order          # optional: one process; every process when left out
    to: { roles: [operator] }
    via: [mail]
  - on: question.unanswered
    to: readers                    # context.unanswered.readers
    via: [mail]

link_base: https://workspace.example.com   # where the panel is; links in messages start here
```

- `on` is one of four event names. Nothing else is an event here; a table
  change is an event trigger's business, not this file's.
- `to` is `deciders` (only with `approval.requested`), `requester` (only with
  `approval.decided`), `readers` (only with `question.unanswered`), or
  `{ roles: [...] }` for any event. Roles are exact names the deployment
  declares.
- `via` names channels; each must exist.
- `link_base` defaults to `DONAT_AUTH_PUBLIC_URL` when the engine's own login
  is on; a deployment with neither is refused at load when any rule exists,
  because every message carries a link.
- A channel's connector must be an instance whose module can notify
  (`telegram`, `smtp` in this spec; Slack, Teams and the others later) and must
  declare the send operation (`message.send`, `mail.send`).

Validation (`donat validate` and boot) refuses: an unknown event, a `to` that
does not fit the event, an unknown role or channel, a channel whose connector
is missing or cannot notify, `process` naming no declared process or set on
another event, `to: deciders` where no published tool has `approval:`, `to:
readers` without `context.unanswered`.

## Who a message reaches

A person receives a notification on a channel only after binding an address
to it themselves. Nobody's address is written in metadata.

- **Binding.** The panel's Settings → Notifications lists the deployment's
  channels. For a Telegram channel, "Connect" shows a one-time link
  `https://t.me/<bot>?start=<code>` (and the code). The person opens it; the
  bot receives `/start <code>` as a verified webhook delivery on the
  instance's route; the engine finds the pending code, stores
  `(subject, role, tenant, channel) → chat_id`, and answers in the chat
  "Connected to <deployment>". A code lives ten minutes and is used once. For
  a mail channel the address is the person's `donat.auth_user.email` when the
  engine's own login is on, confirmed by a code sent to it; otherwise it is
  bound the same way.
- **Who.** For an event, the recipients are the bindings on the rule's
  channels whose `role` the rule admits (`deciders`: a role `approval.by`
  admits for that tool, and never the requester's subject; `requester`: the
  requester's subject and role; `readers`: a role in
  `context.unanswered.readers`; `roles`: those roles) and whose `tenant` is
  the event's tenant. A binding records the role and tenant of the verified
  session that created it; a person who changes role binds again.
- **Unbinding.** The same screen disconnects; `donat notifications forget
  --source <name> --subject <id> --confirm <id>` removes a person's bindings
  (and is part of the person's erasure, beside memory and approvals).

## What a message says

Only what the recipient may already see, and a link:

| Event | Text |
|---|---|
| `approval.requested` | "<requester> asks to run <tool title>. Decide: <link>" |
| `approval.decided` | "Your request to run <tool title> was approved / rejected / failed. <link>" |
| `process.failed` | "<process> <instance id> failed in <state>. <link>" |
| `question.unanswered` | "A question went unanswered (<reason>). <link>" |

Never the call's arguments, a rejection reason, a process's input or a
question's text: a message leaves the deployment for a third party's servers,
and the person reads the details in the panel, signed in, under their own
role. `<requester>` is the requester's display name when the engine keeps one,
else their subject.

The link opens the item in the panel (`/approvals?request=<id>`,
`/processes/<id>`, `/questions/<id>`). Deciding happens there, signed in — the
button in a chat is a link, never a decision (the owner's choice, 2026-12-03;
a decision taken in the chat would make a Telegram account a way to act as a
person, which the engine's authentication rule does not admit).

For Telegram the link is an inline keyboard URL button ("Open"), for mail a
plain link.

## How it is delivered

- **Recorded with the event.** Each event writes one row per recipient and
  channel into `donat.notification_delivery` in the same transaction that
  makes the event true (the approval row inserted or decided, the instance
  set `failed`, the question inserted). An event whose transaction rolls back
  notifies nobody; one that commits is never lost.
- **Sent by a drainable loop.** A worker claims pending rows
  (`for update skip locked`), sends through the connector registry's provider
  operation, and marks `sent`, `failed` (provider refused, with the provider's
  status, never its body) or `unknown` (the send's outcome is ambiguous). A
  Telegram `sendMessage` is at-most-once (ADR declarative-saas/063): an
  ambiguous send is not retried, it is `unknown`. A refused send is retried
  with backoff up to five times, then `failed`. The loop waits with
  `shutdown::idle`.
- **Kept briefly.** Rows older than 30 days are swept.
- **Read.** `list_notification_deliveries` (an engine MCP tool, published to
  the roles `notifications.yaml` `readers:` names — optional) and the panel's
  delivery log show recipient, channel, event, status and time; never an
  address.

## Out of scope here

- Deciding in the chat (above), digests, quiet hours, per-person opt-out of
  one event (a person opts out by disconnecting the channel).
- Slack, Teams, WhatsApp, Google Chat, Matrix as channels — each is a follow-up
  that adds a module's send and its address binding.
- Notifying an application's own customers: that is an application's process
  calling a connector, as it does today.

## Proof

- Conformance, against a stub Telegram Bot API and a stub SMTP server:
  - a waiting call notifies each bound decider once, never the requester,
    never another tenant's decider, with a URL button and no arguments in the
    text;
  - approving notifies the requester; a process failing notifies the role;
    an unanswered question notifies the readers;
  - `/start <code>` binds; an expired or reused code binds nothing; a delivery
    on the route without a valid secret is refused as today;
  - a rolled-back event writes no delivery; a provider 5xx is retried, an
    ambiguous send is `unknown` and not repeated;
  - `validate` refuses each invalid declaration listed above, by name.
- Panel: Settings → Notifications (connect, disconnect) and the delivery log,
  built from Donat design-system blocks, with screenshots.
- Skill: `donat-automation` gains "Telling people" — the file, who receives,
  what a message never contains.

## Phases

1. **Engine, Telegram.** `notifications.yaml` (types, load, validate), the
   three engine tables and their migration, delivery rows written by the four
   events, the delivery loop and sweep, Telegram `message.send` with an inline
   URL button (`reply_markup`), `/start <code>` binding on the instance's
   webhook route, the MCP tools the panel needs (`notification_channels`,
   `connect_notification_channel` → a code and link, `disconnect_notification_channel`,
   `list_notification_deliveries`), `donat notifications forget`, conformance
   against a stub Bot API, the skill section.
2. **Panel.** Settings → Notifications and the delivery log, from DS blocks,
   with screenshots.
3. **Mail.** An `smtp` connector module (`mail.send`, STARTTLS/TLS, a
   deployment's own server) and mail channels with an address confirmed by a
   mailed code.

## Phase 1 as built — where it differs from the text above

Recorded when phase 1 landed; each is the smallest correct thing against the
code as it is.

- **The bot's username is declared**, `bot_username:` on a Telegram channel,
  rather than read with `getMe`: the binding link is
  `https://t.me/<bot_username>?start=<code>`, and a channel without it is
  refused at load.
- **`notifications.source`** names the database the three tables live in
  (default: the tenanted source, else `default`). A delivery is written in its
  event's transaction, so every event a rule names must be kept in that same
  database — the approval source, `context.unanswered`'s source, each named
  process's source; `validate` and boot refuse otherwise, naming the source to
  set.
- **Telegram `config.settings.bot_api_origin`** sends an instance's requests to
  a Bot API server of the deployment's own (Telegram's "local Bot API
  server"); left out, `https://api.telegram.org`. Conformance points it at a
  stub. The connector's contract is 1.1.0: `message.send` takes an optional
  `button_url`, sent as one inline keyboard button "Open".
- **Publication** (ADR 015): the three binding tools go to every role one of
  the rules could reach (deciders: roles some `approval.by` admits; requester:
  roles a supervised tool is published to; readers; listed roles), never to
  the unauthenticated role; `list_notification_deliveries` to `readers:`.
  They are served where `mcp.yaml` is declared, so channels without
  `mcp.yaml` are refused.
- **A person** is named by `approvals.subject` (default `X-Donat-User-Id`), so a
  requester's binding is found under the name their request is kept with.
  `<requester>` is `donat.auth_user.user_alias` when the notification source
  tracks people and the subject is a `user_id`, else the subject.
- **Text and link.** A row keeps the panel path; the loop prefixes `link_base`
  (else `DONAT_AUTH_PUBLIC_URL`) when it sends, appends the link to the text
  and, for Telegram, sends it as the button too.
- **One statement per event, beside the event's own.** The delivery insert is a
  fixed statement run in the event's transaction, not a CTE inside it, so the
  existing approval statements are unchanged. `reject_call` and
  `report_unanswered`, which were one autocommit statement, open a
  transaction only when a rule applies. The same item is told once per binding
  (a unique index), so a call asked again while it waits tells nobody twice.
- **Sending.** A claim marks a row `unknown` (one more attempt) before the send;
  a send with no answer within `DONAT_NOTIFICATION_SEND_TIMEOUT_MILLISECONDS`
  (default 10 s), or a transport failure, stays `unknown`. Only `429` and
  `5xx` are retried, with doubling backoff from
  `DONAT_NOTIFICATION_RETRY_MILLISECONDS` (30 s), up to five attempts; any
  other refusal is `failed` at once with its status.
- **The chat's confirmation** ("Connected to <link_base>") is a delivery row of
  its own event, `channel.connected`, sent by the same loop. A `/start` to a
  channel's bot is answered `200` whether or not it bound.
- **Erasure.** `donat memory forget --subject` also removes the person's
  bindings, codes and deliveries when the tables are in its database.
- **Review fixes (PR #159).** A role a rule names on `approval.requested` is,
  like a decider, never told of the person's own call, and a question's
  readers never include the person who reported it. A process failure is the
  one event whose notice is written under a savepoint: a notice that cannot be
  written is logged and lost, and the failure is still recorded; the rules
  that decide it are the engine's serving now. The sender claims one delivery
  at a time, just before its send, and looks at the shutdown token before
  each, so a stopped sender leaves everything it did not try `pending`. Every
  `/start` to a channel's bot — bare, `/start@<bot>`, with or without a valid
  code — is answered `200`. In a tenanted deployment `validate` warns that a
  process instance started with no caller session belongs to no tenant and
  its failure reaches nobody.
