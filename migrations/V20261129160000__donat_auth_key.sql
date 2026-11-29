-- Access keys: a session for a program that acts without a browser.
--
-- A script, a CI job or an agent running unattended cannot sign in at a page
-- and has nobody to approve it on a consent screen. It is handed a key — and
-- a key is not a second kind of credential. It is a session JWT the engine
-- signs with the same key, verified by the same code, for the one user row it
-- names and the role that row held when it was issued, with one more claim,
-- `key_id`, naming its row here. The value is never stored: there is nothing
-- in this table that could be presented as a key.
--
-- What the row adds is a way to end the key before its token expires. On
-- every request a session carrying `key_id` is honoured only while its row
-- exists, is not revoked and has not expired — besides every check any
-- session of the person's passes (the row not blocked, the same role and
-- tenant, sessions not ended since). Like a session handed to an application,
-- a key is not the person at their browser: it cannot issue keys, approve an
-- application, or end the person's sessions.
--
-- A person issues keys for themselves (`/auth/keys`), and an operator issues
-- one for a service account — a user row with a role and no password — at
-- deploy time (`donat auth key`). There is no HTTP surface that issues a key
-- for anybody else.

create table if not exists donat.auth_key (
    key_id       uuid        primary key default gen_random_uuid(),
    user_id      text        not null references donat.auth_user (user_id) on delete cascade,
    -- What the person calls it, so they can tell their keys apart. One live
    -- key per name and person (the index below); a rotation hands the name
    -- to the key that replaces it.
    name         text        not null check (length(name) between 1 and 200),
    -- The role the row held when the key was issued. A key is honoured only
    -- while the row still holds it, and only while the metadata declares it.
    user_role    text        not null,
    -- The token's `iat`. Set by the issuer rather than defaulted, so that a
    -- rotation can give the new key exactly the lifetime of the old one.
    created_at   timestamptz not null default now(),
    -- The token's `exp`, to the second.
    expires_at   timestamptz not null,
    check (expires_at > created_at),
    -- The last time a request presented it, written at most once a minute
    -- per key — never on every request.
    last_used_at timestamptz,
    -- Null while the key is live. A time in the future is a rotated key's
    -- grace period: it goes on working until then. A time in the past is a
    -- key that has ended.
    revoke_at    timestamptz
);

create unique index if not exists auth_key_live_name_idx
    on donat.auth_key (user_id, name) where revoke_at is null;
create index if not exists auth_key_user_idx on donat.auth_key (user_id);

-- The row changing ends what its person approved, and their keys with it:
-- blocked, given another role or tenant, or its sessions ended. That last one
-- is a password change, an accepted invitation or recovery link, or "sign out
-- everywhere" — and ending the keys there too is the safe default: somebody
-- who changes a password because they think it leaked means everything that
-- acts as them, and a key that should outlive it is one issued again
-- afterwards. A key is revoked rather than deleted, so the person's list
-- still shows what ended and when. A row that is deleted takes its keys with
-- it (the foreign key). The function is redefined whole, with the deletes it
-- already made.
create or replace function donat.auth_user_end_grants() returns trigger
language plpgsql as $$
begin
    delete from donat.auth_code where user_id = old.user_id;
    delete from donat.auth_grant where user_id = old.user_id;
    delete from donat.auth_device_code where user_id = old.user_id;
    update donat.auth_key set revoke_at = now()
     where user_id = old.user_id and (revoke_at is null or revoke_at > now());
    return null;
end
$$;
