-- The draft an editor writes (ADR platform/010, spec 022 phase 2): one set of
-- documents beside the current release, seeded from it, never served.
-- Publishing it is phase 3; until then nothing here changes what a
-- deployment serves.
CREATE TABLE donat_config.draft_document (
    -- The same path rule as `release_document.path` and the engine's
    -- `config_store::is_document_path`.
    path       text PRIMARY KEY CHECK (
                   path ~ '^[^/]+(/[^/]+)*$'
                   AND path !~ '(^|/)\.\.?(/|$)'
               ),
    content    text NOT NULL,
    updated_by text NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- Which release the draft was copied from. Emptiness is not the signal: an
-- editor who deletes every document keeps an empty draft.
CREATE TABLE donat_config.draft_seeded_from (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    release   bigint NOT NULL REFERENCES donat_config.release (number)
);

ALTER TABLE donat_config.journal
    DROP CONSTRAINT journal_action_check,
    ADD CONSTRAINT journal_action_check
        CHECK (action IN ('initialized', 'draft_written', 'draft_deleted')),
    ADD COLUMN path text;
