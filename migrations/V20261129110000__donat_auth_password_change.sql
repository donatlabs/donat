-- A password somebody else knows is changed before it is used for anything.
--
-- Two facts about a row's password that the sign-in acts on.
--
-- `password_must_change` says the password is not the person's own secret
-- any more, or never was: an operator typed it with `donat auth set-password`,
-- or a sign-in found it in a known breach. Whoever signs in with it is let in
-- only as far as choosing a new one — the session they get answers who they
-- are (`GET /auth/session`) and takes a new password (`POST /auth/password`),
-- and is refused everywhere else. It is cleared by the person choosing their
-- own: changing it, accepting an invitation, or accepting a recovery link.
--
-- `last_breach_check_at` is when the password was last screened against known
-- breaches at sign-in, on a deployment that turns the screening on
-- (`DONAT_AUTH_PASSWORD_BREACH_CHECK`). A sign-in screens again only once
-- this is a day old, so a person signing in often does not cost a lookup
-- each time. Null for a password nobody screened at sign-in yet — every new
-- password starts that way.
--
-- Neither column moves `sessions_valid_after`, so neither ends a session by
-- itself; the password change that clears the first does.

alter table donat.auth_user
    add column if not exists password_must_change boolean not null default false;

alter table donat.auth_user
    add column if not exists last_breach_check_at timestamptz;
