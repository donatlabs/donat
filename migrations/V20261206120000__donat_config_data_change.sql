-- Data changes (spec 022): `data/<n>-<slug>.sql` in a release, run once by
-- the applier over DONAT_DATA_CHANGE_DATABASE_URL — a role with rights on
-- the application's tables and none here. A change is recorded `started`
-- before it runs and `done` after it committed; one left `started` (the
-- applier stopped in between) is never run again blindly: the release that
-- carries it is refused until a person says whether it ran.
CREATE TABLE IF NOT EXISTS donat_config.data_change (
    path     text PRIMARY KEY,
    digest   text NOT NULL,
    release  bigint NOT NULL,
    state    text NOT NULL CHECK (state IN ('started', 'done')),
    at       timestamptz NOT NULL DEFAULT now()
);
