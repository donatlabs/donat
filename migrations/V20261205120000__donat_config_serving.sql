-- The processes serving from the configuration store say they are there
-- (spec 022). A release that changes what start-up builds is served by the
-- processes starting again, one at a time: a process stops only while
-- another is ready to answer, or when no other is there at all. A row is
-- refreshed every few seconds and removed when its process stops; one a
-- process left behind when it died ages out by `seen_at`.
CREATE TABLE IF NOT EXISTS donat_config.serving_process (
    id       uuid PRIMARY KEY,
    release  bigint,
    ready    boolean NOT NULL,
    seen_at  timestamptz NOT NULL DEFAULT now()
);
