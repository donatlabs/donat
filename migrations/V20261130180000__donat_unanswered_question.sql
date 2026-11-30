-- Questions an agent could not answer (ADR api-surfaces/035): one row per
-- `report_unanswered` call, where `context.unanswered` in mcp.yaml declares
-- the block.
--
-- Written and read only by the engine. Who asked - role, person, tenant - is
-- taken from the verified session of the call, never from anything the call
-- said; the agent gives only the question, one of four reasons and the names
-- of the tools it tried. No GraphQL, REST or MCP surface reads this table as a
-- resource; tracking it is refused when metadata loads, and the engine's
-- `list_unanswered` and `unanswered_totals` read it with the caller's tenant
-- always applied.
create table if not exists donat.unanswered_question (
    id        uuid        primary key,
    asked_at  timestamptz not null default now(),
    role      text        not null check (role <> ''),
    -- The person: the value of `context.unanswered.subject`.
    subject   text        not null check (subject <> ''),
    -- The registry's spelling of the tenant key, or '' without tenancy.
    tenant    text        not null default '',
    question  text        not null
                          check (question <> '' and char_length(question) <= 500),
    reason    text        not null
                          check (reason in ('no_knowledge', 'no_data', 'not_permitted', 'unclear')),
    -- Tool names the deployment publishes or the engine owns; never free text.
    tried     text[]      not null default '{}'
);

-- A tenant's questions, newest first: `list_unanswered`.
create index if not exists unanswered_question_tenant_time
    on donat.unanswered_question (tenant, asked_at desc, id desc);
-- Erasing one person: `donat memory forget --subject`.
create index if not exists unanswered_question_subject
    on donat.unanswered_question (subject);
-- The retention sweep.
create index if not exists unanswered_question_asked
    on donat.unanswered_question (asked_at);
