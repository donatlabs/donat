-- One approval, one connection: the applications a person has connected.
--
-- Until now a connection had no row of its own — it was whatever refresh
-- token its application held last, and the only way to end one was to end
-- them all ("sign out everywhere", a password change). A grant is the
-- approval itself: which application, for whom, under which role, approved
-- by which session, answered at which address. Every refresh token in its
-- line names it, and so does every session issued under it (the `grant_id`
-- claim), so deleting the row ends the connection whole: its refresh tokens
-- go with it, and the sessions it already issued are refused on the next
-- request rather than when they would have expired
-- (knowledgebase/api-surfaces/decisions/020-*).
--
-- It is deleted by the application handing its token back (`POST
-- /oauth/revoke`, RFC 7009), by the person ending it from their account
-- (`DELETE /auth/applications/{id}`), and by the row changing (the trigger
-- below). A deployment that wants to show people their connections in its own
-- screens tracks this table and grants a select on the person's own rows.

create table if not exists donat.auth_grant (
    grant_id          uuid        primary key default gen_random_uuid(),
    client_id         uuid        not null references donat.auth_client (client_id) on delete cascade,
    user_id           text        not null references donat.auth_user (user_id) on delete cascade,
    -- The role the person held when they approved; a token is issued only
    -- while the row still holds it.
    user_role         text        not null,
    -- Where the code was sent: what the person was shown, and what the list of
    -- their connections shows again.
    redirect_uri      text        not null,
    -- When the session that approved was issued, in Unix seconds. The grant is
    -- as alive as that session: once the person's sessions are ended, it
    -- redeems nothing.
    session_issued_at bigint      not null,
    created_at        timestamptz not null default now(),
    -- The last time the application renewed its session under this grant.
    last_used_at      timestamptz not null default now()
);

create index if not exists auth_grant_user_idx on donat.auth_grant (user_id);

-- A refresh token now names its grant and nothing else: who, as what and for
-- which application are the grant's. The tokens issued before this migration
-- carry none, so they are dropped — an application connected before it signs
-- the person in once more.
drop table if exists donat.auth_refresh_token;

create table donat.auth_refresh_token (
    token_hash text        primary key,
    grant_id   uuid        not null references donat.auth_grant (grant_id) on delete cascade,
    expires_at timestamptz not null default now() + interval '30 days',
    created_at timestamptz not null default now()
);

create index if not exists auth_refresh_token_grant_idx on donat.auth_refresh_token (grant_id);
create index if not exists auth_refresh_token_expires_idx on donat.auth_refresh_token (expires_at);

-- The row changing ends its connections, as it ended its refresh tokens
-- before: the grants go, and their refresh tokens with them.
create or replace function donat.auth_user_end_grants() returns trigger
language plpgsql as $$
begin
    delete from donat.auth_code where user_id = old.user_id;
    delete from donat.auth_grant where user_id = old.user_id;
    return null;
end
$$;
