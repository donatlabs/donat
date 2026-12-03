-- File attachments on a `local` backend: the SQL half of the engine's own
-- signed URLs (ADR declarative-saas/105).
--
-- An S3 download URL is presigned per row by `donat.s3_presigned_url`. A local
-- backend has no store to presign anything, so the engine serves the bytes on
-- its own route and the URL carries the engine's own capability — the same
-- one the completion call carries, under the purpose `download`.
--
-- The split is the one ADR 033 fixed: the engine derives the day-scoped key
-- once per request (`donat_storage::day_key`) and passes it in as a literal;
-- only the per-row HMAC runs here. The deployment secret never reaches SQL, so
-- what a statement log keeps stops working the next day.
--
-- Kept character-for-character in step with `donat_storage::token` and
-- `donat_storage::file_url`: the payload is `<purpose>:<id>:<expires>`, the
-- signature HMAC-SHA256 under the day key, base64url without padding.

create extension if not exists pgcrypto;

create or replace function donat.file_signature(
    day_key bytea,
    purpose text,
    id      uuid,
    expires bigint
)
returns text
language sql
immutable
strict
parallel safe
as $$
    -- 32 bytes encode to 44 base64 characters, below the 76 at which
    -- `encode` would insert a line break.
    select rtrim(
        translate(
            encode(
                hmac(
                    convert_to(purpose || ':' || id::text || ':' || expires::text, 'UTF8'),
                    day_key,
                    'sha256'
                ),
                'base64'
            ),
            '+/',
            '-_'
        ),
        '='
    )
$$;

-- `path_prefix` is the engine's own route (`<external base>/v1/files/`), and
-- the id is the only thing appended to it: no caller string is ever part of
-- the path.
create or replace function donat.file_url(
    day_key     bytea,
    purpose     text,
    path_prefix text,
    id          uuid,
    expires     bigint
)
returns text
language sql
immutable
strict
parallel safe
as $$
    select path_prefix || id::text
        || '?exp=' || expires::text
        || '&sig=' || donat.file_signature(day_key, purpose, id, expires)
$$;
