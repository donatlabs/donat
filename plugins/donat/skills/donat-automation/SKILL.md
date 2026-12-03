---
name: donat-automation
description: Use when something must happen on a schedule, when a row changes, when an outside system calls in, or when people must be told that something waits for them - cron triggers, event triggers, verified inbound webhooks, actions, notifications.yaml, and which of them need no receiver at all.
---

# Scheduling, reacting, and being called

Almost none of this needs a service you write. The reflex — "a trigger fires a
webhook, so somebody must receive it" — is wrong for three of the four
primitives, and knowing which is the difference between a YAML change and a
new system to operate.

| Requirement | Primitive | Receiver? |
|---|---|---|
| "if nobody answers within N, do X" | process wait + `deadline` + `on_timeout` | **none** |
| "when this row changes, notify/index/log" | event trigger + in-process handler | **none** (Go host) |
| "the provider calls us back" | inbound connector webhook | **none** |
| "make a document / call a library" | action without `handler:` + Go function | **none** (Go host) |
| "at 03:00 UTC, call *that* system" | cron trigger | a URL, which usually already exists |
| "every N minutes, for each tenant, pull from *their* account" | cron trigger with `invoke` | **none** |
| "when the token is saved, sync once" | event trigger with `invoke` | **none** |
| "every night, for every active store, start the flow" | cron trigger with `invoke: { command }` | **none** |

The two "(Go host)" rows depend on the engine running inside a Go program —
see `donat-embedded-go`. On the standalone `donat-server`, those same
declarations deliver to a URL instead, and then a receiver is real work.
**Establish which host you are targeting before promising either.**

## "Run it every night" is usually a process deadline

The reflex is cron. Most of the time the requirement is not "at a fixed time",
it is "if this has not happened within N, do that" — and that is a wait with a
deadline, which needs no receiver on any host:

```yaml
- id: await_customer_confirmation
  wait:
    signal: booking_transition_recorded
    correlate: { booking_id: { state: reserve_slot, field: booking_id } }
    deadline: { state: reserve_slot, field: hold_expires_at }
    next: route_hold_transition
    on_timeout: expire_hold        # ← the timer, in-engine

- id: expire_hold
  command: { name: expire_booking_hold, run_as: booking_worker, next: expired }
```

Expiring a hold, releasing an abandoned checkout, escalating an unanswered
approval, dunning a failed renewal — the petshop implements every one this way.
The work is a command; the schedule is the deadline; nothing polls.

**Ask which it is:** *"is this 'at a particular time', or 'if nothing happens
within a while'?"* The second is far more common and much cheaper.

## A cron schedule that means a local time

A `schedule:` with no `timezone:` is UTC, which is what every existing trigger
is. "09:00 for the customer" is a different thing, and it needs the zone —
otherwise it drifts by an hour twice a year:

```yaml
- name: send_reminders
  webhook: '{{REMINDER_URL}}'
  schedule: "0 9 * * 1-5"
  timezone: Europe/Berlin
  dst:
    skipped_time: fire_after_gap   # or: skip
    repeated_time: fire_at_first   # or: fire_at_second
```

`dst` is **required** with `timezone` and refused without it; metadata that
omits it does not load. That is deliberate: on the spring transition the local
time may not exist and on the autumn one it happens twice, and only the author
knows whether a missed nightly run should be made up late (`fire_after_gap`) or
dropped (`skip`, which is logged, never silent). `repeated_time` picks which of
the two instants is *the* run — it fires once either way.

**Ask:** *"on the night the clocks change, should this run late or not at all?"*

## Invoke — a schedule or a row change that runs a declared target

A trigger does not have to end at a URL. `invoke` names an action or a
command that already exists, the classic role it runs as, and which columns
of the triggering row become its session variables and arguments. The engine
runs it in-process, by the same path a GraphQL call would take — so the
target's `permissions`, guards and tenant scoping are the ones every client
gets. No receiver, no minted token, no request back to `/v1/graphql`.

```yaml
# cron_triggers.yaml — pull each workspace's issues as its owner, with its token
- name: pull_linear_issues
  schedule: "*/5 * * * *"
  retry_conf: { num_retries: 3, retry_interval_seconds: 30 }
  invoke:
    action: linear_issues                  # actions.yaml; role must be in its permissions
    session:
      role: user
      vars:
        x-donat-user-id:   { column: owner }
        x-donat-tenant-id: { column: owner }
    foreach:                               # the rows that are work items
      table: { schema: public, name: workspace }
      where: { linear_token: { _is_null: false } }
    arguments:
      token: { column: linear_token }      # write-only column: bindable here, never selectable
    then:                                  # one command per item of the answer
      foreach: $
      command: ingest_linear_issue
      arguments: { identifier: { item: identifier }, title: { item: title } }

# a schedule that starts a flow: the command carries start_process, and the
# occurrence's own due time is its idempotency key
- name: nightly_settlement
  schedule: "0 3 * * *"
  invoke:
    command: start_settlement
    session: { role: operator, vars: { x-donat-tenant-id: { column: id } } }
    foreach: { table: { schema: public, name: store }, where: { status: { _eq: active } } }
    arguments:
      store_id: { column: id }
      occurrence: { occurrence: scheduled_time }
```

`examples/petshop/metadata/cron_triggers.yaml` is a whole one with its test
beside it: every morning each active subscription starts its renewal.

On an event trigger the same block has no `foreach`: the row is the one that
changed (NEW on insert/update, OLD on delete).

- **Exactly one target.** `webhook` xor `invoke`; inside `invoke`, `action`
  xor `command`. `then` follows an action's answer and has no place on a
  command target. `donat validate` names the trigger that gets this wrong.
- **The session is declared, never implied.** `role` must be on the target's
  permissions; `vars` are `x-donat-*` / `x-hasura-*` only, and each should be
  `{ column: … }` — a `literal` user id runs every row as that one person. On a tenanted
  source a command target (or a `then` command) runs as a tenant: the one
  the session binds, or else — when the row's table is tenant-scoped by a
  key column — the row's own, so a domain's triggers composed under a
  tenancy overlay run per tenant without naming it. A row with no tenant
  fails its work item; a table that is not scoped by a column must bind
  the variable, or validate refuses.
- **`foreach.where` is closed:** `_is_null`, `_eq` against a literal, `_and`.
  It is a cross-tenant, permission-free read, which is why it stays small.
  `unnest: [{ column: team_ids, as: team_id }]` fans one row out per array
  element; the alias is a column for binds and for `key`.
- **A bound secret is never journaled.** `donat.trigger_invocations.input`
  shows `***` for any column the role cannot select. That is the contract a
  write-only token was declared under.
- **`{ occurrence: scheduled_time }` is the occurrence's due time** — the
  same on every retry and on every replica, so it is the idempotency key of
  a scheduled command (`idempotency: { key: { argument: … } }`). Cron only:
  an event trigger has no occurrence, and validate refuses it there.
- **Two engines may share one database.** Each delivers only the cron
  occurrences, events and work items of the triggers its own metadata
  declares; another engine's are left for it, and what no engine has
  delivered or retried in a day is dropped (a trigger removed everywhere) —
  so a trigger removed and restored within a day delivers its backlog. Event
  triggers are installed by `donat migrate` from one metadata, which removes
  the ones it does not declare: two engines that both have event triggers
  declare the same ones.
- **At-least-once, per work item.** The occurrence expands into one journal
  row per work item; each is retried on its own under the trigger's
  `retry_conf`. The handler and the `then` command must be idempotent —
  give the command a unique key or an idempotency key.
- `DONAT_CRON_INVOKE_EXPAND_LIMIT` (100) caps work items per poll;
  `DONAT_INVOKE_THEN_LIMIT` (100) caps items of one answer — a larger answer
  is an error that names the cap, never a silent truncation.

**Ask:** *"who is this running as, for each row?"* If the answer is "nobody in
particular", it is a webhook to a system that has its own credentials; if it
is "that customer", it is an `invoke`.

## Event triggers — reacting to a write

Declared on the table, fired after the write commits.

```yaml
event_triggers:
  - name: on_loan_recorded
    definition:
      enable_manual: false
      insert: { columns: "*" }
      update: { columns: [status] }     # only a status change fires it
    retry_conf: { num_retries: 3, interval_sec: 5, timeout_sec: 60 }
    webhook: http://in-process/events   # required by the shape; not dialled in-process
```

In the Go host, a function registered under the trigger's name is called
in-process once the transaction commits — no HTTP, no second service:

```go
donat.On(reg, "on_loan_recorded", func(ctx context.Context, ev donat.Event[gen.Loan]) error {
    return nil // notify, index, emit a metric
})
```

- On `update`, `columns` is the **trigger set** — the event fires only when one
  of those columns changed. `"*"` on a busy table is a firehose.
- `payload` inside an operation spec narrows what is **delivered**, separately
  from what triggers it. Deliver the minimum.
- **Gotcha:** retry field names differ from cron's. Event triggers use
  `interval_sec` / `timeout_sec`; cron uses `retry_interval_seconds` /
  `timeout_seconds`. Copying one into the other silently takes defaults.

Two rules that hold on either host:

**An event trigger is not a way to enforce a rule.** It runs after the write
committed. Anything that must *prevent* a bad write is a permission, a
validator, a constraint or a command guard.

**Two writes that must be atomic are not a trigger either.** If a row must
exist if and only if the engine's write exists, a post-commit handler loses it
on a crash. That is `ExecuteTx` in the Go host, or one command with both steps —
which is the better answer wherever it fits, because it needs no Go at all.

## Inbound webhooks — being called, without a receiver

When a *provider* calls in, you do not build an endpoint. The engine exposes
`/v1/connectors/{instance}/webhooks`, verifies the signature against the
connector's `webhook_secret`, and advances a parked process.

```yaml
# connector
config:
  webhook_secret: { value_from_env: STRIPE_WEBHOOK_SECRET }
  settings: { checkout_event: with_payment }   # the event also says what was paid
```

```yaml
# process — a wait on the provider's event rather than on a signal
- id: await_payment
  wait:
    webhook:
      connector: stripe_live
      trigger: checkout.session.completed   # the one Stripe event the engine reads
      correlate:
        client_reference_id: { input: order_id }
      guard:
        rule: paid_through_the_link              # paid, and through this order's own link
        with:
          payment_status: { event: payment_status }
          payment_link: { event: payment_link }
          expected_link: { input: payment_link_id }
    deadline: 1h
    next: confirmed
    on_timeout: timed_out
```

- The Stripe module reads one event, `checkout.session.completed`, and gives
  a process `checkout_session_id`, `client_reference_id` (a uuid) and
  `payment_status`; with `settings: { checkout_event: with_payment }` also
  `payment_link`, `amount_total` and `currency`. Other Stripe events are
  verified, audited and refused; a process cannot wait on them.
- `client_reference_id` is a parameter the buyer can put on *any* Payment
  Link of the account: correlating on it says which order a buyer claims to
  pay for, not what was paid. Guard on `payment_link` (or `amount_total` and
  `currency`) being the order's own, or a cheap link pays for an expensive
  order.
- `correlate` binds the delivery to **this** instance by a domain key. Without
  it, an authentic webhook advances the wrong order.
- `guard` is a rule over the event's own fields — an authentic, correlated
  delivery saying "failed" must not be read as success.
- The signature is verified before anything is matched. A webhook is a signed
  message, not a trusted caller.

This is the primitive most often replaced by a hand-written receiver. Check it
first. (Connectors are standalone-server only; the embedded host refuses them.)

## Actions — a function, not necessarily a service

An action is a typed GraphQL query or mutation. Where its body lives depends on
one key:

- **without `handler:`** — resolved in-process by a registered Go function.
  Bounded, typed, checked at boot. See `donat-embedded-go`.
- **with `handler:`** — an HTTP service you build and operate. That one is a
  real escalation.

```yaml
actions:
  - name: render_loan_receipt
    definition:
      type: mutation
      arguments: [{ name: loan_id, type: uuid! }]
      output_type: LoanReceipt
    permissions:
      - role: member
```

Three things to get right either way:

1. **`permissions` must not be empty.** An action with no permission entries is
   available to **every role** — the one place in the metadata where absent
   means allowed rather than denied. Always list the roles.
2. **`forward_client_headers: false`** unless there is a reason. Forwarding
   sends the caller's credentials onward.
3. **A handler must never read the database directly.** Every read goes back
   through the API as a declared role, or you have built a second permission
   model. An in-process function is held to the same rule — it reads back
   through the engine.

## Database triggers: the narrow carve-out

A PL/pgSQL trigger is not automatically forbidden, but it is the last resort,
because it is invisible to `donat validate`, binds every writer, and cannot see
the caller's role.

**Acceptable:** mechanical bookkeeping with no domain content — stamping
`updated_at`, maintaining a search vector.

**Not acceptable:** anything a command, validator, permission or constraint can
express. "Grant a role when the row is approved" is a command with two steps.
"Stamp a timestamp on a status transition" is a command step. Written as
triggers, those rules leave the permission model and your partner can no longer
read what governs their business.

**The exception worth naming:** writes donat does not mediate — an auth service
inserting into its own table, a bulk import. Nothing declarative can intercept
those, so a trigger is the only place. Say so in a comment, and keep it to the
minimum.

## Telling people — notifications.yaml

"Tell the manager when a call waits for them", "tell me when my request is
approved", "tell ops when a refund flow fails" — about the engine's own events
— is `notifications.yaml`, never a bot service, a trigger or a process of
your own:

```yaml
# notifications.yaml
channels:
  - name: telegram
    connector: workspace_bot       # a telegram instance declaring message.send
    bot_username: acme_ops_bot     # links are https://t.me/<bot>?start=<code>
notify:
  - { on: approval.requested, to: deciders, via: [telegram] }   # approval.by, never the asker
  - { on: approval.decided,   to: requester, via: [telegram] }  # approved / rejected / failed
  - { on: process.failed, process: refund_order, to: { roles: [operator] }, via: [telegram] }
  - { on: question.unanswered, to: readers, via: [telegram] }   # context.unanswered.readers
link_base: https://panel.acme.example    # else DONAT_AUTH_PUBLIC_URL
readers: [owner]                         # who gets list_notification_deliveries
```

- **Four events only.** A row changing is an event trigger's business. `to`
  must fit the event (`deciders` only with `approval.requested`, `requester`
  only with `approval.decided`, `readers` only with `question.unanswered`);
  `{ roles: [...] }` fits all of them. `validate` refuses a mismatch by name.
- **Who receives.** People who bound a chat themselves, at a role the rule
  admits, in the event's tenant. No address — chat id, email — ever goes in
  metadata. A person connects in the panel (`connect_notification_channel`
  gives a ten-minute, one-use code; they send `/start <code>` to the bot) and
  disconnects there. The bindings tools go to every role a rule can reach.
- **What a message never contains:** the call's arguments, a rejection
  reason, a process's input, a question's text. It says what happened and
  links to the panel, where the person reads the details signed in. The
  button in the chat opens the panel; it never approves anything.
- The events must be kept in the database notifications live in
  (`notifications.source`, default the tenanted source or `default`): a
  notice is written in the same transaction as its event, and a send that
  got no answer is never repeated (`unknown` in the delivery log).
- **`process.failed` in a tenanted deployment** reaches the tenant the
  instance's caller session carries. An instance started with none — by a
  cron trigger, or a start as a fixed role — belongs to no tenant, and its
  failure reaches nobody; `validate` warns. Start such a process with an
  `invoke` that binds the tenant variable when its failures must be told.
- Telling a business's own customers ("text the client their order
  shipped") is still a process calling a connector — not this file.

## Choosing

| What they said | Primitive |
|---|---|
| "if nobody approves in two days, escalate" | process wait + `deadline` + `on_timeout` |
| "release the hold when it expires" | same |
| "when an order is paid, tell the warehouse" | event trigger + handler |
| "when an order is paid, also write our audit row" | one command with both writes, or `ExecuteTx` |
| "Stripe calls us when payment settles" | inbound connector webhook |
| "generate a PDF" | action without `handler:` + Go function |
| "call our legacy system on a schedule" | cron trigger → the URL that system already exposes |
| "every five minutes, pull each customer's data with their token" | cron trigger with `invoke: { action, foreach, then }` |
| "every night, start the settlement flow for every store" | cron trigger with `invoke: { command, foreach }` |
| "when the integration token is saved, sync once" | event trigger with `invoke` |
| "tell the manager in Telegram when a call waits for approval" | `notifications.yaml`, `to: deciders` |
| "tell ops when a flow fails" | `notifications.yaml`, `on: process.failed` |

## Talking about it to a non-technical partner

> - Is this "at a particular time", or "if nothing happens within a while"?
> - When it fires, what should happen — and is there already a system that
>   would do it, or would we be building one?
> - If it fires twice by accident, what breaks?
> - The provider calling us — do they sign their messages? (If they don't know,
>   that is a question for them, and it matters.)

The third decides whether the receiver must be idempotent, and it is far
cheaper to ask now.

## Checklist

1. Timer work modelled as a process deadline wherever it fits.
2. Host established before promising an in-process handler.
3. Retry field names correct for the trigger kind.
4. Event trigger update `columns` narrowed to what should really fire it.
5. Delivered payload minimal — it leaves the permission system.
6. Nothing atomic implemented as a post-commit handler.
7. Inbound: `webhook_secret`, `correlate`, `guard`, `deadline`, `on_timeout`.
8. Every action lists its `permissions`.
8a. Every `invoke` names a role already on its target, binds the tenant
    variable where the source is tenanted, and its command is idempotent.
9. Database triggers only for mechanical bookkeeping or unmediated writes, each
   with a comment saying which.
10. Telling staff about approvals, failed processes or unanswered questions is
    `notifications.yaml`: no address in metadata, no content in a message.
11. `donat validate` green; a fired trigger observed, not assumed.

## Files to read

- [`examples/petshop/metadata/flows/grooming-booking.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop/metadata/flows/grooming-booking.yaml)
  — a `deadline` + `on_timeout` replacing a scheduled job
- [`examples/petshop/metadata/flows/checkout-payment.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop/metadata/flows/checkout-payment.yaml)
  — timers and routed provider errors in one flow
- [`crates/conformance/tests/it/process_inbound.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/it/process_inbound.rs)
  — signed provider delivery advancing a parked wait, end to end
- [`crates/conformance/tests/it/cron_triggers.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/it/cron_triggers.rs)
  and [`event_triggers.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/it/event_triggers.rs)
  — the delivery contract CI asserts
- [`crates/conformance/tests/it/invoke_triggers.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/it/invoke_triggers.rs)
  — a cron tick pulling per tenant with a write-only token, a `then` command
  running as that tenant, a schedule starting a command directly
- [`examples/lending-golang/handlers.go`](https://github.com/donatlabs/donat/blob/main/examples/lending-golang/handlers.go)
  — in-process event handlers, no webhook
- [`examples/lending-golang/metadata/actions.yaml`](https://github.com/donatlabs/donat/blob/main/examples/lending-golang/metadata/actions.yaml)
  — an action resolved by a Go function instead of a handler
