-- What a kept call needs to be refused once the connection or access key it
-- was asked through has ended (spec 014, ADR api-surfaces 019).
--
-- A session this engine issued to an MCP client names the connection it was
-- handed under (donat.auth_grant); an access key's session names the key
-- (donat.auth_key). Both end the session the moment their row does, on every
-- live request. The request remembers which, beside the person's row, and at
-- approval the engine reads that row again too: the call is refused if the
-- connection is gone, or the key revoked, expired, or issued for a role the
-- metadata no longer declares. A session a person signed in for themselves,
-- or one from an outside issuer or an authentication hook, leaves both
-- columns null.
alter table donat.approval_request
    add column if not exists engine_grant_id uuid,
    add column if not exists engine_key_id   uuid;

-- A connection or a key belongs to a session this engine issued, and a
-- session is one or the other, never both.
alter table donat.approval_request
    drop constraint if exists approval_request_engine_credential_check;
alter table donat.approval_request
    add constraint approval_request_engine_credential_check check (
        (engine_grant_id is null or engine_user_id is not null)
        and (engine_key_id is null or engine_user_id is not null)
        and (engine_grant_id is null or engine_key_id is null));
