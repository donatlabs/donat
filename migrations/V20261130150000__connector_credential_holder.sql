-- Per-person upstream credentials (spec 021 §3, ADR api-surfaces/028).
--
-- A company MCP server published through `mcp.yaml`'s `upstreams:` may be
-- called with each person's own account at it (`credential.oauth2.holder:
-- person`), rather than with one account the deployment holds. Such a row
-- names the person it is used for in `holder`, and that person's tenant in
-- `holder_tenant`, as the tenant registry spells the key.
--
-- Every row written before this migration, and every connector or
-- deployment-held upstream row written after it, keeps `holder = ''` and
-- `holder_tenant = ''`. Its sealing AAD is byte-identical to before (see
-- crates/server/src/credentials/keys.rs), so existing rows still open.
--
-- `subject` stays the provider's own account identifier, recorded so an
-- operator can tell two authorizations apart. `holder` is the donat person a
-- per-person row is used for, and only for a call that person made: it grants
-- nothing, never maps to a role, and never enters a permission decision. Both
-- are bound into a person row's sealing AAD, so a sealed token lifted into
-- another person's row does not open.

alter table donat.connector_credential
    add column if not exists holder        text not null default '',
    add column if not exists holder_tenant text not null default '';

alter table donat.connector_credential
    drop constraint if exists connector_credential_pkey;
alter table donat.connector_credential
    add constraint connector_credential_pkey
        primary key (source, connector, instance, holder_tenant, holder, subject);

-- `donat connector credentials revoke --holder` and `donat tenancy erase`
-- find a person's rows by holder and by tenant; deployment rows are left out.
create index if not exists connector_credential_holder_idx
    on donat.connector_credential (holder_tenant, holder) where holder <> '';

comment on column donat.connector_credential.subject is
    'The provider''s own account identifier, recorded so an operator can tell two authorizations apart. Never a permission input.';
comment on column donat.connector_credential.holder is
    'The person (session subject) a per-person upstream credential is used for; '''' for a deployment credential. Never a role, never part of a permission decision.';
comment on column donat.connector_credential.holder_tenant is
    'The holder''s tenant, as the tenant registry spells the key; '''' for a deployment credential or an untenanted deployment.';
