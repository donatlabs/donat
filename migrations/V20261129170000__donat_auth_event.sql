-- The sign-in journal: what happened to whose account, and when.
--
-- One row per thing a person or an application did to an account that an
-- operator may later need to account for — a sign-in, a refused sign-in and
-- why, a password changed, every session ended, an application connected or
-- ended, an access key issued or revoked. Not every request, and not every
-- refresh of a token an application already holds: those are the ordinary
-- life of a session, and a row for each would bury the events that matter.
--
-- Append-only, and written by the engine alone, best-effort: a row that
-- could not be written is logged and fails no sign-in. A deployment reads it
-- through its own permissions, like any table — the default deployment
-- grants its operator a read, and nothing may write it over the API.
--
-- No secret is ever written here: no password, typed or stored; no token,
-- code, refresh token, key or link. What a refused sign-in records is the
-- address that was typed and where it came from — enough to see somebody
-- being guessed at, and nothing that would let a reader sign in.

create table if not exists donat.auth_event (
    event_id   bigint      generated always as identity primary key,
    at         timestamptz not null default now(),
    kind       text        not null check (kind in (
        'sign_in',
        'sign_in_sso',
        'sign_in_failed',
        'sign_out_everywhere',
        'password_changed',
        'password_change_required',
        'recovery_requested',
        'invitation_accepted',
        'application_connected',
        'application_ended',
        'application_revoked',
        'device_approved',
        'device_denied',
        'key_issued',
        'key_rotated',
        'key_revoked'
    )),
    -- Whose account. Not a foreign key: the journal outlives a deleted row,
    -- which is when somebody most needs to read what it did.
    user_id    text,
    -- The address typed at a sign-in that names no row — a refused sign-in
    -- is recorded whether or not the address belongs to anybody.
    email      text,
    -- The application, for an event about a connection.
    client_id  uuid,
    -- The access key, for an event about a key.
    key_id     uuid,
    -- The client address as the sign-in throttle counts it: the peer, or the
    -- address a trusted proxy wrote (`DONAT_AUTH_CLIENT_IP_HEADER`).
    address    text,
    -- What else the kind says: a sign-in's method or provider, a refusal's
    -- reason. Never a secret.
    detail     jsonb       not null default '{}'::jsonb
);

create index if not exists auth_event_user_at_idx on donat.auth_event (user_id, at);
create index if not exists auth_event_at_idx on donat.auth_event (at);
