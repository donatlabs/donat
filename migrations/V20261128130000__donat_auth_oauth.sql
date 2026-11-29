-- Applications that act for a person: the engine as an OAuth 2.1
-- authorization server, for clients of its MCP endpoint.
--
-- An MCP client that is told `401` at `/mcp` discovers this server, registers
-- itself, sends the person to approve it, and exchanges the code it gets back
-- for a token (knowledgebase/api-surfaces/decisions/018-*). The token is an
-- ordinary session of the person's — same signature, same one role, ended by
-- the same things — so nothing here is a second kind of credential. These
-- three tables hold only what that exchange has to remember between requests.
--
-- None of them is managed over HTTP beyond the OAuth routes themselves, and
-- none has a row a deployment needs to write: track them and grant a role a
-- permission only to *see* which applications people have connected.

create schema if not exists donat;

-- A client that registered itself (RFC 7591).
--
-- Public clients only: there is no secret column, because a client that runs
-- on somebody's machine cannot keep one. What stands in for it is PKCE on
-- every exchange and an exact match on `redirect_uris` — a code is only ever
-- sent to an address the client named when it registered.
--
-- Registration is open, as the protocol requires, so a row here says nothing
-- about trust: it is a name and a set of addresses somebody claimed. A person
-- approving a connection is shown both.
create table if not exists donat.auth_client (
    client_id     uuid        primary key default gen_random_uuid(),
    client_name   text,
    redirect_uris text[]      not null,
    created_at    timestamptz not null default now()
);

-- An authorization code: one approval, on its way to becoming a token.
--
-- Stored as a SHA-256 of the code, never the code — whoever reads this table
-- cannot redeem what is in it. A row lives for a minute and is deleted by the
-- exchange that redeems it, so a code works once.
create table if not exists donat.auth_code (
    code_hash      text        primary key,
    client_id      uuid        not null references donat.auth_client (client_id) on delete cascade,
    user_id        text        not null references donat.auth_user (user_id) on delete cascade,
    -- The role the person held when they approved. The token is issued for
    -- the role the row holds at redemption; if the two differ, it is not
    -- issued at all.
    user_role      text        not null,
    redirect_uri   text        not null,
    code_challenge text        not null,
    -- When the session that approved was issued, in Unix seconds. An approval
    -- is as alive as that session: redeemed after the person's sessions were
    -- ended, it yields nothing.
    session_issued_at bigint   not null,
    expires_at     timestamptz not null default now() + interval '1 minute',
    created_at     timestamptz not null default now()
);

-- A refresh token: the right to a new session without asking the person
-- again, for a while.
--
-- Also stored hashed, and also single-use: redeeming one deletes it and issues
-- its successor. It carries no rights of its own — every redemption re-reads
-- the person's row, and one that descends from a session issued before the
-- row's sessions were last ended (`donat.auth_user.sessions_valid_after`)
-- redeems nothing.
create table if not exists donat.auth_refresh_token (
    token_hash text        primary key,
    client_id  uuid        not null references donat.auth_client (client_id) on delete cascade,
    user_id    text        not null references donat.auth_user (user_id) on delete cascade,
    user_role  text        not null,
    -- Copied from the code, and from each refresh token to its successor: the
    -- issue time of the session that approved the first of the line. Not the
    -- time this row was written — a successor written a moment after the
    -- person signed out of everything is still a grant from before they did.
    session_issued_at bigint not null,
    expires_at timestamptz not null default now() + interval '30 days',
    created_at timestamptz not null default now()
);

create index if not exists auth_code_expires_idx on donat.auth_code (expires_at);
create index if not exists auth_refresh_token_user_idx on donat.auth_refresh_token (user_id);
create index if not exists auth_refresh_token_expires_idx on donat.auth_refresh_token (expires_at);

-- What somebody approved, they approved as the person their row was then.
--
-- When the row stops being that — blocked or unblocked, given another role or
-- another tenant, or with its sessions ended (a password changed, "sign out
-- everywhere") — every code and refresh token issued for it is deleted, here,
-- in the transaction that changed the row. Here rather than in the engine
-- because the row has several writers: the sign-in routes, the deploy-time
-- commands, and whatever role a deployment granted an update on it. A rule
-- each of them has to remember is a rule one of them forgets, and the one
-- that forgets leaves an application signed in as somebody who was just
-- locked out.
--
-- It deletes what exists when the row changes. A grant written a moment later
-- by an exchange that was already under way is caught by the other half of
-- the rule: `session_issued_at`, which the token endpoint holds against the
-- row every time.
create or replace function donat.auth_user_end_grants() returns trigger
language plpgsql as $$
begin
    delete from donat.auth_code where user_id = old.user_id;
    delete from donat.auth_refresh_token where user_id = old.user_id;
    return null;
end
$$;

drop trigger if exists auth_user_end_grants on donat.auth_user;
create trigger auth_user_end_grants
    -- Every update, decided by the condition below and not by a column list:
    -- a list names the columns a statement set, and misses a change another
    -- trigger made to the row on its way in.
    after update on donat.auth_user
    for each row
    when (
        old.blocked is distinct from new.blocked
        or old.user_role is distinct from new.user_role
        or old.tenant_id is distinct from new.tenant_id
        or old.sessions_valid_after is distinct from new.sessions_valid_after
    )
    execute function donat.auth_user_end_grants();
