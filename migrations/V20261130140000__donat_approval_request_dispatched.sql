-- A call of a company MCP server's tool, approved (spec 021 §6): an HTTP call
-- cannot be undone by a rollback, so its approval is two transactions — the
-- request is marked `dispatched` and committed, then the call is sent and the
-- outcome recorded. A request left `dispatched` (the engine stopped between
-- the two) is never sent again: at most once.
--
-- The decision rule is the one V20261129130000 left, with `dispatched` among
-- the decided: `decider_subject` stays nullable there, because forgetting a
-- person who decided clears it.
alter table donat.approval_request drop constraint if exists approval_request_status_check;
alter table donat.approval_request add constraint approval_request_status_check check (
    status in ('pending', 'dispatched', 'executed', 'rejected', 'failed', 'expired'));
alter table donat.approval_request drop constraint if exists approval_request_decision_check;
alter table donat.approval_request add constraint approval_request_decision_check check (
    (status in ('pending', 'expired')
        and decided_at is null and decider_role is null and decider_subject is null)
    or (status in ('dispatched', 'executed', 'rejected', 'failed')
        and decided_at is not null and decider_role is not null));
