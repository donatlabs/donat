-- Why an approval of a company MCP server's call made nothing, and the call
-- waits again (spec 021 §6, ADR api-surfaces/034): `{code, message}`, shown to
-- the person who asked beside their request. The commonest is that the call is
-- made with their own account at the server (`holder: person`) and it is not
-- connected, or the server refused it even after it was renewed; connecting
-- it, and an approval again, sends the call. A server that could not be
-- reached says so the same way.
--
-- Set when an approved call goes back to waiting, cleared when it is approved
-- again. Null for every other request, so existing answers stay identical.
alter table donat.approval_request
    add column if not exists not_made jsonb
        check (not_made is null or jsonb_typeof(not_made) = 'object');
