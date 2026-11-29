-- A device without a browser, connected by a person who signs in on another.
--
-- A command-line tool, or an agent running on a machine nobody sits at, cannot
-- open a consent screen and has no address to be answered at. RFC 8628 gives
-- it another way: it asks for two codes, shows the person the short one, and
-- polls the token endpoint while the person types that code into the panel on
-- a device they are signed in on and approves. What it is handed in the end is
-- the same thing every connected application is handed — a session of the
-- person's, under one grant (knowledgebase/api-surfaces/decisions/018-* and
-- 020-*) — so nothing here is a second kind of credential either.

-- Which grants a client registered for (RFC 7591 `grant_types`).
--
-- Every client registered before this migration asked for the code flow and
-- its refresh tokens, so that is the default. A client registered for the
-- device grant only has no address to be answered at — `redirect_uris` may be
-- empty — and is never sent through the consent screen.
alter table donat.auth_client
    add column if not exists grant_types text[] not null
        default '{authorization_code,refresh_token}';

-- One device asking to be connected, from the moment it asks until it is
-- handed a session, refused, or too late.
--
-- `device_code_hash` is the SHA-256 of the code the device polls with — a long
-- random value, stored hashed like every code here, so whoever reads this
-- table cannot redeem what is in it. `user_code` is the short code the person
-- types, kept normalized (eight characters, no dash): it is short enough to
-- guess, so it is unique only among codes still waiting for an answer, lives
-- ten minutes, and guessing it is throttled per client address.
--
-- A row is deleted by the poll that finds it answered or expired, so a code
-- works once; one nobody polled again is swept by whoever starts the next
-- device flow.
create table if not exists donat.auth_device_code (
    device_code_hash  text        primary key,
    user_code         text        not null,
    client_id         uuid        not null references donat.auth_client (client_id) on delete cascade,
    status            text        not null default 'pending'
        check (status in ('pending', 'approved', 'denied')),
    -- Who approved, the role they held, and when the session they approved
    -- with was issued (Unix seconds) — null until somebody approves. The grant
    -- the poll creates is as alive as that session, exactly as one made from
    -- an authorization code is.
    user_id           text        references donat.auth_user (user_id) on delete cascade,
    user_role         text,
    session_issued_at bigint,
    -- How long the device must wait between two polls. A device that asks
    -- sooner is told to slow down and must wait five seconds longer from then
    -- on (RFC 8628 §3.5).
    interval_seconds  integer     not null default 5,
    last_polled_at    timestamptz,
    expires_at        timestamptz not null default now() + interval '10 minutes',
    created_at        timestamptz not null default now(),
    check (
        status <> 'approved'
        or (user_id is not null and user_role is not null and session_issued_at is not null)
    )
);

create unique index if not exists auth_device_code_pending_user_code_idx
    on donat.auth_device_code (user_code) where status = 'pending';
create index if not exists auth_device_code_expires_idx on donat.auth_device_code (expires_at);
create index if not exists auth_device_code_user_idx on donat.auth_device_code (user_id);

-- The row changing ends what its person approved, and a device code they
-- approved that its device has not collected yet is an approval like a code
-- on its way: it goes too. The function is redefined whole, with the deletes
-- it already made.
create or replace function donat.auth_user_end_grants() returns trigger
language plpgsql as $$
begin
    delete from donat.auth_code where user_id = old.user_id;
    delete from donat.auth_grant where user_id = old.user_id;
    delete from donat.auth_device_code where user_id = old.user_id;
    return null;
end
$$;
