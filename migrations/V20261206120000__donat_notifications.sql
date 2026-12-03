-- Notifications (spec 023, ADR api-surfaces/038): the addresses people bound
-- themselves, the one-time codes they bind with, and one row per message the
-- engine owes somebody.
--
-- Written and read only by the engine. No GraphQL, REST or MCP surface reads
-- these tables as a resource; tracking one is refused when metadata loads.
-- Whose a binding is - person, role, tenant - is taken from the verified
-- session that asked for its code, never from anything the chat said.

-- One person's address on one channel, at one role, in one tenant.
create table if not exists donat.notification_binding (
    id         uuid        primary key default gen_random_uuid(),
    channel    text        not null check (channel <> ''),
    subject    text        not null check (subject <> ''),
    role       text        not null check (role <> ''),
    -- The registry's spelling of the tenant key, or '' without tenancy.
    tenant     text        not null default '',
    -- Where the channel reaches the person: a Telegram chat id. Never shown
    -- by any tool.
    address    text        not null check (address <> ''),
    created_at timestamptz not null default now(),
    unique (channel, subject, role, tenant)
);
-- Erasing one person: `donat notifications forget --subject`.
create index if not exists notification_binding_subject
    on donat.notification_binding (subject);
-- Who an event reaches: the bindings of a tenant, a role and a channel.
create index if not exists notification_binding_recipients
    on donat.notification_binding (tenant, role, channel);

-- A code a signed-in person was shown, to send back through the channel.
-- Only its hash is kept; it is used once and lives ten minutes.
create table if not exists donat.notification_code (
    code_hash  bytea       primary key,
    channel    text        not null check (channel <> ''),
    subject    text        not null check (subject <> ''),
    role       text        not null check (role <> ''),
    tenant     text        not null default '',
    created_at timestamptz not null default now(),
    expires_at timestamptz not null,
    used_at    timestamptz
);
create index if not exists notification_code_subject
    on donat.notification_code (subject);
create index if not exists notification_code_expires
    on donat.notification_code (expires_at);

-- One message owed to one binding. Written in the transaction that makes its
-- event true; sent after it by the engine's delivery loop.
create table if not exists donat.notification_delivery (
    id                uuid        primary key default gen_random_uuid(),
    event             text        not null check (event in (
                          'approval.requested', 'approval.decided', 'process.failed',
                          'question.unanswered', 'channel.connected')),
    -- The approval request, the process instance or the question it is about.
    item              text        not null,
    channel           text        not null check (channel <> ''),
    -- A binding removed takes what it was still owed with it.
    binding_id        uuid        not null
                          references donat.notification_binding (id) on delete cascade,
    recipient_subject text        not null,
    recipient_role    text        not null,
    tenant            text        not null default '',
    -- What the message says: a notice and a link, never the item's content.
    body              text        not null,
    link              text,
    -- pending: not sent yet. sent: the provider took it. failed: the provider
    -- refused it, as many times as a refusal is tried. unknown: a send was
    -- started and what came of it is not known; it is never sent again.
    status            text        not null default 'pending'
                          check (status in ('pending', 'sent', 'failed', 'unknown')),
    attempts          integer     not null default 0 check (attempts >= 0),
    next_attempt_at   timestamptz not null default now(),
    -- The provider's HTTP status of the last refusal; never its body.
    provider_status   integer,
    created_at        timestamptz not null default now(),
    updated_at        timestamptz not null default now()
);
-- The loop's claim: what is due, oldest first.
create index if not exists notification_delivery_due
    on donat.notification_delivery (next_attempt_at)
    where status = 'pending';
-- The log a reader reads: a tenant's deliveries, newest first.
create index if not exists notification_delivery_tenant_time
    on donat.notification_delivery (tenant, created_at desc, id desc);
-- One notice per item, event and binding: an event told twice is told once.
create unique index if not exists notification_delivery_once
    on donat.notification_delivery (event, item, binding_id);
create index if not exists notification_delivery_binding
    on donat.notification_delivery (binding_id);
-- The retention sweep.
create index if not exists notification_delivery_created
    on donat.notification_delivery (created_at);
