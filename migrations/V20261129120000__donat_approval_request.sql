-- Calls an agent made through a published MCP tool that `approval:` in
-- mcp.yaml holds for a person's decision (spec 014).
--
-- Written and read only by the engine. Whose a request is - role, person,
-- tenant, session - is taken from the verified session of the request that
-- made it, never from a tool argument. No GraphQL, REST or MCP surface reads
-- this table as a resource; tracking it is refused when metadata loads.
create table if not exists donat.approval_request (
    id                uuid        primary key default gen_random_uuid(),
    tool              text        not null check (tool <> ''),
    arguments         jsonb       not null check (jsonb_typeof(arguments) = 'object'),
    -- sha256 of arguments::text; jsonb text is canonical.
    call_hash         bytea       not null,
    requester_role    text        not null check (requester_role <> ''),
    requester_subject text        not null check (requester_subject <> ''),
    -- The registry's spelling of the tenant key, or '' without tenancy.
    tenant            text        not null default '',
    -- The verified session's variables, role selectors removed.
    session_json      jsonb       not null check (
                          jsonb_typeof(session_json) = 'object'
                          and pg_column_size(session_json) <= 65536),
    status            text        not null default 'pending' check (
                          status in ('pending', 'executed', 'rejected', 'failed', 'expired')),
    created_at        timestamptz not null default now(),
    expires_at        timestamptz not null,
    decided_at        timestamptz,
    decider_role      text,
    decider_subject   text,
    rejection         text,
    result            jsonb,
    result_omitted    boolean     not null default false,
    error             jsonb       check (error is null or jsonb_typeof(error) = 'object'),
    constraint approval_request_decision_check check (
        (status in ('pending', 'expired')
            and decided_at is null and decider_role is null and decider_subject is null)
        or (status in ('executed', 'rejected', 'failed')
            and decided_at is not null and decider_role is not null
            and decider_subject is not null)),
    constraint approval_request_outcome_check check (
        (rejection is not null) = (status = 'rejected')
        and (error is null or status = 'failed')
        and (result is null or status = 'executed')),
    -- The person who decides is not the person who asked ...
    constraint approval_request_four_eyes check (
        decider_subject is null or decider_subject <> requester_subject),
    -- ... and does not decide at the desk the call was asked at.
    constraint approval_request_two_desks check (
        decider_role is null or decider_role <> requester_role)
);

-- One waiting request per person, desk, tenant and call.
create unique index if not exists approval_request_one_waiting
    on donat.approval_request (requester_role, requester_subject, tenant, tool, call_hash)
    where status = 'pending';
-- What waits, per tenant, oldest first.
create index if not exists approval_request_queue
    on donat.approval_request (tenant, created_at, id) where status = 'pending';
-- One person's own requests, newest first.
create index if not exists approval_request_requester
    on donat.approval_request (requester_role, requester_subject, tenant, created_at desc);
-- The sweep.
create index if not exists approval_request_expiry
    on donat.approval_request (expires_at) where status = 'pending';
create index if not exists approval_request_decided
    on donat.approval_request (decided_at) where decided_at is not null;
-- Erasure of one person.
create index if not exists approval_request_subject
    on donat.approval_request (requester_subject);
