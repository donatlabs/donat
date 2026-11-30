-- A person connecting their own account at a company MCP server
-- (ADR api-surfaces/033, spec 021 §3).
--
-- `GET /connect/<upstream>` starts an OAuth2 authorization for whoever is
-- signed in to the engine, and `GET /connect/<upstream>/callback` finishes
-- it. Between the two, the engine keeps one row here: which upstream, for
-- which person in which tenant, and the PKCE verifier the provider will ask
-- for. The `state` the provider carries back is kept only as its SHA-256, so
-- the table never holds a value that could finish somebody's authorization;
-- the verifier is sealed under `DONAT_CREDENTIAL_KEY`, bound to the state's
-- hash and the holder, as a stored token is.
--
-- A row is spent by the one statement that reads it (`DELETE … RETURNING`),
-- and lives ten minutes at most; expired rows are removed whenever a
-- connection starts or finishes. Nothing reads this table over any API.

create table if not exists donat.upstream_connect (
    state_hash    bytea       primary key,
    source        text        not null,
    upstream      text        not null,
    holder        text        not null check (holder <> ''),
    holder_tenant text        not null,
    verifier      bytea       not null,
    created_at    timestamptz not null default now(),
    expires_at    timestamptz not null
);

create index if not exists upstream_connect_expires_idx
    on donat.upstream_connect (expires_at);

-- The sign-in journal records each step of a person connecting, finishing,
-- being refused, and disconnecting an upstream account. Never a code, a
-- state or a token: the upstream's name, and why a step was refused.
alter table donat.auth_event drop constraint if exists auth_event_kind_check;
alter table donat.auth_event add constraint auth_event_kind_check check (kind in (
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
    'key_revoked',
    'upstream_connect_started',
    'upstream_connected',
    'upstream_connect_refused',
    'upstream_disconnected'
));
