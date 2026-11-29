-- The people this deployment lets in.
--
-- The engine keeps its own users (see
-- knowledgebase/api-surfaces/decisions/014-*). A row here is who somebody is
-- to this deployment: how they are recognised when they sign in — a password,
-- a single sign-on identity, or both — and the one role their session is
-- issued for.
--
-- It is written by the sign-in routes (`/auth/*`, `/sso/callback`) and by the
-- deploy-time `donat auth` commands. There is no management API over it. A
-- deployment that wants to list, invite, block or change its people tracks
-- this table in its metadata and grants a role a permission on it, like any
-- other table — and should leave `password_hash` out of every permission it
-- writes.
--
-- A row can exist before the person has ever signed in — that is what an
-- invitation is. Such a row has no `sso_user_id` and no `password_hash`; the
-- first single sign-on that resolves to it links it, and accepting an
-- invitation gives it a password.

create schema if not exists donat;

create table if not exists donat.auth_user (
    -- This deployment's own name for the person, and what a session carries
    -- as the user id. For somebody who arrived through single sign-on it
    -- starts out equal to `sso_user_id`; for somebody who registered or was
    -- invited without one it is generated.
    user_id      text        primary key default gen_random_uuid()::text,

    -- Which single sign-on provider vouches for the person, and that provider's
    -- identifier for them. The pair is unique (below), so two rows can never
    -- answer for the same provider identity — and two providers that happen to
    -- issue the same identifier are two different people. Both null until the
    -- first single sign-on.
    sso_provider text,
    sso_user_id  text,

    -- Lower-cased; what a password login looks a row up by. Not unique on its
    -- own — an address is what a provider says about somebody, and a row that
    -- merely carries one must not be able to block another's sign-in — but
    -- unique among rows that can sign in with a password (below).
    user_email   text,

    -- Whether the address is known to be this person's. True for a row a
    -- deployment created or a provider vouched for; false for a row somebody
    -- registered themselves, which nobody has checked. A single sign-on is
    -- never linked by address to a row whose address is unverified: otherwise
    -- registering with somebody else's address would capture their sign-in.
    email_verified boolean   not null default true,

    -- A name to show. Filled once, and never overwritten by a provider —
    -- somebody who corrected it here keeps the correction.
    user_alias   text,

    -- The role a session for this person is issued for. Always a role the
    -- deployment's metadata declares; null on an invited row that has not been
    -- given one, in which case the first single sign-on decides it.
    user_role    text,

    -- The role the provider's own answer resolved to at the last single
    -- sign-on, or null when it named none. It is how a role the provider gave
    -- is told from one somebody assigned here: `user_role` equal to this is
    -- the provider's, and stops applying when the provider stops saying it —
    -- a person removed from a group does not keep the group's role.
    sso_role     text,

    -- The tenant this person belongs to, on a deployment that declares
    -- tenancy. A session carries it as the tenancy variable; a request can
    -- never supply it.
    tenant_id    text,

    -- `pbkdf2-sha256$<iterations>$<salt>$<hash>`, or null for somebody who
    -- cannot sign in with a password. Never a password.
    password_hash text,

    -- Set, the person cannot sign in and every session they hold is refused.
    blocked      boolean     not null default false,

    -- A session issued before this moment is refused. Moved forward when a
    -- password changes, so the sessions of whoever knew the old one end.
    sessions_valid_after timestamptz not null default 'epoch',

    -- What the engine noted about the row, e.g. which provider created it.
    metadata     jsonb       not null default '{}'::jsonb,

    created_at   timestamptz not null default now(),
    updated_at   timestamptz not null default now(),

    -- An address is what a password login finds a row by and what an
    -- invitation is sent to, so a row never carries something that is not one.
    -- Held here rather than in any one writer because there are several — the
    -- sign-in routes, the deploy-time commands, and whatever role a deployment
    -- grants an insert — and a rule each of them has to remember is a rule one
    -- of them forgets. The shape only: something, an `@`, something with a dot
    -- in it, and no spaces.
    constraint auth_user_email_is_an_address check (
        user_email is null
        or user_email ~ '^[^@[:space:]]+@[^@[:space:]]+[.][^@[:space:]]+$'
    )
);

-- One row per provider identity.
create unique index if not exists auth_user_sso_identity_key
    on donat.auth_user (sso_provider, sso_user_id)
    where sso_user_id is not null;

-- The email fallback of a single sign-on looks a row up by
-- `lower(user_email)`, and so does the check that an address is not already
-- somebody else's.
create index if not exists auth_user_email_idx
    on donat.auth_user (lower(user_email));

-- One password per address: a login by email and password has to mean one
-- row. Rows without a password are not constrained, for the reason given on
-- `user_email`.
create unique index if not exists auth_user_password_email_key
    on donat.auth_user (lower(user_email))
    where password_hash is not null;

-- An invitation: the right to set a password on one row, once, for a while.
--
-- The id is the secret. Whoever holds the link `<public url>/invitation/<id>`
-- may choose the password of `user_id` until `expires_at`, and then never
-- again. It is created by `donat auth invite`, by a role a deployment
-- granted an insert permission on this table, or — a recovery link — by the
-- person themselves.
--
-- The engine sends no mail. A row here is the event: a deployment that wants
-- links delivered declares an event trigger on this table, and what receives
-- it builds the link from `id` and addresses it from the row's user.
create table if not exists donat.auth_invitation (
    id          uuid        primary key default gen_random_uuid(),
    user_id     text        not null references donat.auth_user (user_id) on delete cascade,
    -- Why the link exists: somebody was invited, or somebody who already had
    -- a password asked for a way to choose a new one (`POST /auth/recovery`,
    -- where a deployment turned it on). The right is the same either way; the
    -- difference is what the message that carries the link should say, and
    -- that a recovery link lasts an hour.
    purpose     text        not null default 'invitation'
                            check (purpose in ('invitation', 'recovery')),
    -- The address the link is for: the user's, as it was when the link was
    -- made. Written by the trigger below on insert and held there on update,
    -- whatever a statement says. It is here so that the row is the whole
    -- message — whatever delivers the link has the address and the id in the
    -- one event, and looks nothing up — and so that a link is good only while
    -- the row still has the address it was sent to.
    email       text,
    expires_at  timestamptz not null default now() + interval '7 days',
    accepted_at timestamptz,
    created_at  timestamptz not null default now()
);

create index if not exists auth_invitation_user_idx
    on donat.auth_invitation (user_id);

create or replace function donat.auth_invitation_address() returns trigger
language plpgsql as $$
begin
    if tg_op = 'INSERT' then
        new.email := (
            select u.user_email from donat.auth_user u where u.user_id = new.user_id
        );
    else
        new.email := old.email;
    end if;
    return new;
end
$$;

drop trigger if exists auth_invitation_address on donat.auth_invitation;
create trigger auth_invitation_address
    before insert or update on donat.auth_invitation
    for each row
    execute function donat.auth_invitation_address();
