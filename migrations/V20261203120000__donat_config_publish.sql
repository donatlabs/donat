-- Publishing (ADR platform/010, spec 022 phase 3): an editor queues the draft
-- as a release; the applier, a separate `donat apply` process, checks it and
-- makes it current or refuses it, and says why on the release.
ALTER TABLE donat_config.release
    ADD COLUMN state text NOT NULL DEFAULT 'applied'
        CHECK (state IN ('queued', 'applied', 'refused')),
    ADD COLUMN outcome text,
    ADD COLUMN decided_at timestamptz;

-- Releases made before this migration were current or had been; from now on
-- a release starts queued unless the deploy-time `config init` says otherwise.
ALTER TABLE donat_config.release ALTER COLUMN state SET DEFAULT 'queued';

-- One release waits for the applier at a time.
CREATE UNIQUE INDEX release_one_queued ON donat_config.release ((true))
    WHERE state = 'queued';

ALTER TABLE donat_config.journal
    DROP CONSTRAINT journal_action_check,
    ADD CONSTRAINT journal_action_check CHECK (action IN (
        'initialized', 'draft_written', 'draft_deleted', 'published', 'applied', 'refused',
        'unserved'
    ));
