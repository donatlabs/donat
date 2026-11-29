-- What a kept call needs to be refused for a person the engine has locked out
-- since they asked, and to forget the person who decided it (spec 014, ADR
-- api-surfaces 019).
--
-- When the session that asked was one this engine issued (its own login,
-- ADR api-surfaces 014), the request remembers which row it was issued for,
-- when, and for which tenant. At approval the engine reads that row again,
-- as it does on every live request, and refuses to run the call if the row
-- is gone, blocked, holds another role or tenant, or had its sessions ended
-- after the session was issued. A session from an outside issuer or an
-- authentication hook leaves the three columns null: the engine holds no row
-- to read for it.
alter table donat.approval_request
    add column if not exists engine_user_id   text,
    add column if not exists engine_issued_at bigint,
    add column if not exists engine_tenant    text;

alter table donat.approval_request
    drop constraint if exists approval_request_engine_session_check;
alter table donat.approval_request
    add constraint approval_request_engine_session_check check (
        (engine_user_id is null) = (engine_issued_at is null)
        and (engine_tenant is null or engine_user_id is not null));

-- `donat approvals forget --subject` erases a person from the requests they
-- decided as well as removing the ones they asked: a decided request may then
-- name no person who decided it. Who decided is still recorded by role.
alter table donat.approval_request
    drop constraint if exists approval_request_decision_check;
alter table donat.approval_request
    add constraint approval_request_decision_check check (
        (status in ('pending', 'expired')
            and decided_at is null and decider_role is null and decider_subject is null)
        or (status in ('executed', 'rejected', 'failed')
            and decided_at is not null and decider_role is not null));

-- Erasure of one person who decided.
create index if not exists approval_request_decider
    on donat.approval_request (decider_subject) where decider_subject is not null;
