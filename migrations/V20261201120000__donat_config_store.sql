-- Where a deployment's declarations live when they are not files
-- (knowledgebase/platform/decisions/010, spec 022). Phase 1: releases, their
-- documents and the current pointer, written only by the deploy-time
-- `donat config init`; serving reads the current release.
CREATE SCHEMA donat_config;

CREATE TABLE donat_config.release (
    number     bigserial PRIMARY KEY,
    -- Not unique: publishing an earlier release again is a new release
    -- with the same content.
    digest     text NOT NULL,
    status     text NOT NULL DEFAULT 'current'
               CHECK (status IN ('current', 'superseded')),
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- A document's path has one spelling and stays inside the configuration:
-- `/`-separated segments, none empty, `.` or `..` (so no leading or trailing
-- `/`, no `//`). The engine's `config_store::is_document_path` is the same
-- rule.
CREATE TABLE donat_config.release_document (
    release bigint NOT NULL REFERENCES donat_config.release (number),
    path    text NOT NULL CHECK (
                path ~ '^[^/]+(/[^/]+)*$'
                AND path !~ '(^|/)\.\.?(/|$)'
            ),
    content text NOT NULL,
    PRIMARY KEY (release, path)
);

-- One current release, ever: a singleton row.
CREATE TABLE donat_config.current (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    release   bigint NOT NULL REFERENCES donat_config.release (number)
);

CREATE TABLE donat_config.journal (
    id      bigserial PRIMARY KEY,
    at      timestamptz NOT NULL DEFAULT now(),
    actor   text NOT NULL,
    action  text NOT NULL CHECK (action IN ('initialized')),
    release bigint REFERENCES donat_config.release (number)
);
