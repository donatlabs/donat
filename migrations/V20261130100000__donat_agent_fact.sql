-- Facts an agent remembers for the person it works for (ADR api-surfaces/030):
-- "customer 42 pays by bank transfer". Written and read only by the engine,
-- through the `remember_fact` and `recall_facts` MCP tools, on behalf of the
-- caller and only for the caller: every statement is keyed by (role, subject,
-- tenant) taken from the verified session, never from a tool argument.
--
-- A fact is about something (`about`) and on a topic (`topic`). A newer fact on
-- the same topic about the same thing closes the older one (`invalid_at`), so
-- what is recalled is what is true now and what was true before stays
-- readable as history. Like a stored query, a fact is untrusted input — an
-- agent wrote it — and expires.
create table if not exists donat.agent_fact (
    id          uuid        primary key,
    role        text        not null,
    subject     text        not null check (subject <> ''),
    tenant      text        not null default '',
    about       text        not null check (about <> ''),
    topic       text        not null check (topic <> ''),
    fact        text        not null check (fact <> ''),
    valid_at    timestamptz not null default now(),
    invalid_at  timestamptz,
    expires_at  timestamptz not null
);

-- One live fact per caller, subject of the fact and topic.
create unique index if not exists agent_fact_live_idx
    on donat.agent_fact (role, subject, tenant, about, topic)
    where invalid_at is null;

create index if not exists agent_fact_scope_idx
    on donat.agent_fact (role, subject, tenant, valid_at desc);

create index if not exists agent_fact_expiry_idx
    on donat.agent_fact (expires_at);
