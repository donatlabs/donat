-- The call journal: one row per call into the engine, where `journal:` in
-- mcp.yaml declares one (ADR api-surfaces 025).
--
-- Written and read only by the engine. Who made a call - role, person,
-- tenant, the session variables the deployment records - is taken from the
-- verified session of the call, never from anything the call said. No
-- argument and no result is kept. No GraphQL, REST or MCP surface reads this
-- table as a resource; tracking it is refused when metadata loads, and the
-- engine's journal tools read it with the caller's tenant always applied.
create table if not exists donat.call_log (
    -- Chosen by the engine before the row is queued, so a flush retried after
    -- an answer that never arrived writes the row once.
    id             uuid        primary key,
    started_at     timestamptz not null,
    duration_ms    integer     not null check (duration_ms >= 0),
    surface        text        not null check (surface in ('graphql', 'mcp', 'rest')),
    -- The tool, the RESTified endpoint, or a GraphQL operation's kind and
    -- root fields (`query product, category`). Null when nothing could be
    -- read from the call.
    operation      text,
    -- The operation name a GraphQL request gave.
    operation_name text,
    role           text        not null check (role <> ''),
    -- The person: the value of `journal.subject`, null when the session
    -- carries none.
    subject        text,
    -- The registry's spelling of the tenant key, or '' without tenancy.
    tenant         text        not null default '',
    -- The session variables `journal.record` names, lower-cased, that the
    -- session carried.
    recorded       jsonb       not null default '{}'::jsonb
                               check (jsonb_typeof(recorded) = 'object'),
    status         text        not null check (status in ('ok', 'refused', 'error')),
    error_code     text,
    -- The caller's own `X-Request-Id`, when it sent one.
    request_id     text
);

-- A tenant's calls, newest first: `rows: shared`.
create index if not exists call_log_tenant_time
    on donat.call_log (tenant, started_at desc, id desc);
-- One person's calls in a tenant, newest first: `rows: own`.
create index if not exists call_log_subject_time
    on donat.call_log (tenant, subject, started_at desc, id desc);
-- One tool's calls in a tenant.
create index if not exists call_log_operation_time
    on donat.call_log (tenant, operation, started_at desc);
-- The retention sweep.
create index if not exists call_log_started
    on donat.call_log (started_at);
