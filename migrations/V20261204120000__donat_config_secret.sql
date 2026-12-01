-- Secrets the editors keep (ADR platform/010, spec 022 phase 6): a value a
-- declaration reads by an environment variable's name (`value_from_env`,
-- `from_env`), written through the configuration tools, sealed under
-- DONAT_CREDENTIAL_KEY and never returned by any tool, route or role.
CREATE TABLE donat_config.secret (
    -- The variable a declaration names. Never one of the engine's own
    -- (`DONAT_…`): those configure the engine, not the application.
    variable   text PRIMARY KEY CHECK (variable ~ '^[A-Z][A-Z0-9_]*$' AND variable !~ '^DONAT_'),
    -- nonce || ciphertext || tag, bound to the variable's name.
    sealed     bytea NOT NULL,
    updated_by text NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE donat_config.journal
    DROP CONSTRAINT journal_action_check,
    ADD CONSTRAINT journal_action_check CHECK (action IN (
        'initialized', 'draft_written', 'draft_deleted', 'published', 'applied', 'refused',
        'unserved', 'secret_written', 'secret_deleted'
    ));
