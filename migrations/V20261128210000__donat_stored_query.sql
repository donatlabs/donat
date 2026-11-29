-- Question-to-call pairs an agent stored through the `store_query` MCP tool
-- (spec 013).
--
-- Written and read only by the engine, on behalf of the caller, and only for
-- the caller: every statement is keyed by (role, subject, tenant), and the
-- engine takes all three from the verified session, never from a tool
-- argument. No GraphQL, REST or MCP surface reads this table as a resource.
--
-- A pair is untrusted input: an agent wrote it. It is proven against the
-- caller's published tools before it is stored and again every time it is
-- served, expires at `expires_at`, and is served labelled as agent-written.
create table if not exists donat.stored_query (
    -- For the live pair: derived from (role, subject, tenant, question), so
    -- storing the same question again addresses the same row. A superseded
    -- copy gets a random id.
    id            uuid        primary key,
    role          text        not null,
    -- The value of the session variable `context.store_query.subject` names
    -- (default X-Donat-User-Id). Never empty.
    subject       text        not null check (subject <> ''),
    -- The tenant claim, or '' in an untenanted deployment. Tenancy refuses an
    -- empty claim, so '' is never a tenant.
    tenant        text        not null default '',
    -- Trimmed, one line, at most 512 bytes (checked by the engine).
    question      text        not null check (question <> ''),
    tool          text        not null,
    arguments     jsonb       not null check (jsonb_typeof(arguments) = 'object'),
    tags          text[]      not null default '{}',
    -- When this question was first stored, and when it was last stored.
    created_at    timestamptz not null default now(),
    stored_at     timestamptz not null default now(),
    expires_at    timestamptz not null,
    -- Set on the copy kept when the same question is stored with another
    -- call. A superseded row is never served.
    superseded_at timestamptz
);

-- Every read the tools make: one caller's live pairs.
create index if not exists stored_query_scope_idx
    on donat.stored_query (role, subject, tenant)
    where superseded_at is null;

-- The expiry sweep.
create index if not exists stored_query_expiry_idx
    on donat.stored_query (expires_at);

-- Erasure of one person.
create index if not exists stored_query_subject_idx
    on donat.stored_query (subject);
