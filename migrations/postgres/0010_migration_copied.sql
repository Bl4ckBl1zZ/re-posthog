-- What `migrate copy` has written, so that a second run can tell a change at the source
-- from one that somebody made here. The one made here wins.
CREATE TABLE migration_copied (
    source text NOT NULL,
    entity text NOT NULL,
    -- The key at the target, as a JSON object.
    key text NOT NULL,
    -- A short hash of each column as it was written.
    columns jsonb NOT NULL,
    -- The run that saw the row last. Rows that a whole run did not see are gone at the
    -- source.
    run text NOT NULL,
    PRIMARY KEY (source, entity, key)
);
CREATE INDEX migration_copied_run ON migration_copied (source, entity, run);

-- Persons and groups as they were at the source when they were copied: 8 bytes for each
-- property, made of hashes of its name and value. A later run tells from it what changed
-- there and what changed here, and which persons were deleted there.
CREATE TABLE migration_persons (
    source text NOT NULL,
    team_id bigint NOT NULL,
    uuid uuid NOT NULL,
    hashes bytea NOT NULL,
    PRIMARY KEY (source, team_id, uuid)
);
CREATE TABLE migration_groups (
    source text NOT NULL,
    team_id bigint NOT NULL,
    type_index smallint NOT NULL,
    group_key text NOT NULL,
    hashes bytea NOT NULL,
    PRIMARY KEY (source, team_id, type_index, group_key)
);

-- Members of static cohorts that were copied, with the run that saw them last.
CREATE TABLE migration_members (
    source text NOT NULL,
    cohort_id bigint NOT NULL,
    team_id bigint NOT NULL,
    person_uuid uuid NOT NULL,
    run text NOT NULL,
    PRIMARY KEY (source, cohort_id, team_id, person_uuid)
);

-- What the source has promised to delete and still has. The copy of events must leave it
-- out: events of a person until `requested_at`, or one event.
CREATE TABLE migration_deletions (
    source text NOT NULL,
    team_id bigint NOT NULL,
    kind text NOT NULL CHECK (kind IN ('person', 'event')),
    key uuid NOT NULL,
    requested_at timestamptz NOT NULL,
    PRIMARY KEY (source, team_id, kind, key)
);
