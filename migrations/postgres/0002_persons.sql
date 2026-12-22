-- Persons and groups. Postgres is the source of truth; ClickHouse has copies
-- that are fed from person_outbox.
-- No foreign keys to teams: a team is deleted by a job, in small steps.

-- Versions only go up, also when a deleted person or id returns, or ClickHouse
-- would keep the old row. A new row starts at the current time in microseconds;
-- every change sets greatest(version + 1, that time). Rows copied from PostHog
-- keep its much smaller versions.

CREATE TABLE persons (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    team_id bigint NOT NULL,
    uuid uuid NOT NULL,
    properties jsonb NOT NULL DEFAULT '{}',
    is_identified boolean NOT NULL DEFAULT false,
    version bigint NOT NULL DEFAULT (extract(epoch FROM clock_timestamp()) * 1000000)::bigint,
    created_at timestamptz NOT NULL,
    UNIQUE (team_id, uuid),
    UNIQUE (team_id, id)
);

CREATE TABLE person_distinct_ids (
    team_id bigint NOT NULL,
    distinct_id text NOT NULL,
    person_id bigint NOT NULL,
    version bigint NOT NULL DEFAULT (extract(epoch FROM clock_timestamp()) * 1000000)::bigint,
    PRIMARY KEY (team_id, distinct_id),
    -- A distinct id can only point to a person of its own team.
    FOREIGN KEY (team_id, person_id) REFERENCES persons (team_id, id)
);
CREATE INDEX person_distinct_ids_person ON person_distinct_ids (team_id, person_id);

-- Ids seen only on events without person processing. When one of them is
-- identified later, its earlier events need an override.
CREATE TABLE personless_distinct_ids (
    team_id bigint NOT NULL,
    distinct_id text NOT NULL,
    is_merged boolean NOT NULL DEFAULT false,
    PRIMARY KEY (team_id, distinct_id)
);

-- Deleted persons. A person's uuid is derived from its distinct id, so the same
-- uuid is used again if that id returns. A deletion therefore covers only events
-- with a timestamp and an ingestion time up to requested_at. Deleting again adds a
-- row, because the older one may still have events to delete.
CREATE TABLE person_deletions (
    team_id bigint NOT NULL,
    person_uuid uuid NOT NULL,
    delete_events boolean NOT NULL,
    requested_at timestamptz NOT NULL DEFAULT now(),
    events_deleted_at timestamptz,
    PRIMARY KEY (team_id, person_uuid, requested_at)
);

-- Single deleted events. Copying from PostHog must not bring them back.
CREATE TABLE event_deletions (
    team_id bigint NOT NULL,
    event_uuid uuid NOT NULL,
    requested_at timestamptz NOT NULL DEFAULT now(),
    events_deleted_at timestamptz,
    PRIMARY KEY (team_id, event_uuid)
);

CREATE TABLE group_types (
    project_id bigint NOT NULL REFERENCES projects ON DELETE CASCADE,
    type_index smallint NOT NULL CHECK (type_index BETWEEN 0 AND 4),
    group_type text NOT NULL,
    name_singular text,
    name_plural text,
    PRIMARY KEY (project_id, type_index),
    UNIQUE (project_id, group_type)
);

CREATE TABLE groups (
    team_id bigint NOT NULL,
    type_index smallint NOT NULL CHECK (type_index BETWEEN 0 AND 4),
    group_key text NOT NULL,
    properties jsonb NOT NULL DEFAULT '{}',
    version bigint NOT NULL DEFAULT (extract(epoch FROM clock_timestamp()) * 1000000)::bigint,
    created_at timestamptz NOT NULL,
    PRIMARY KEY (team_id, type_index, group_key)
);

-- Changes for ClickHouse, written in the transaction that makes the change and
-- deleted after they are inserted there.
CREATE TABLE person_outbox (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('person', 'override', 'group')),
    payload jsonb NOT NULL
);

-- Persons that were merged into another one. An import of the old uuid then means
-- that person. A merge writes its row in the same transaction, and also changes
-- the rows that led to the merged person.
CREATE TABLE merged_persons (
    team_id bigint NOT NULL,
    uuid uuid NOT NULL,
    person_id bigint NOT NULL,
    PRIMARY KEY (team_id, uuid),
    FOREIGN KEY (team_id, person_id) REFERENCES persons (team_id, id) ON DELETE CASCADE
);
CREATE INDEX merged_persons_person ON merged_persons (team_id, person_id);

-- The last batch applied for each team, written in the same transaction. Applying
-- a batch with a merge twice can give another result, so the first one is kept.
CREATE TABLE person_batches (
    team_id bigint PRIMARY KEY,
    token text NOT NULL,
    -- With the uuid of each event. Properties that several results share are in it
    -- once, compressed: a copy per event could pass Postgres' limit of 1 GB.
    results bytea NOT NULL
);

-- Cookieless visitors get a daily id made with a salt. Rows older than the last
-- day that any time zone is still in are deleted, which makes the ids anonymous.
CREATE TABLE cookieless_salts (
    day date PRIMARY KEY,
    salt bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE cookieless_visitors (
    team_id bigint NOT NULL,
    day date NOT NULL,
    visitor bytea NOT NULL,
    identifies integer NOT NULL DEFAULT 0,
    session_id uuid,
    last_seen_at timestamptz,
    -- A batch counts once, also if it is processed again.
    last_batch text,
    PRIMARY KEY (team_id, day, visitor)
);

-- What ingestion could not use, as counts: refused merges, unknown tokens, lost
-- log records, warnings from the SDKs. The sample must not hold personal data.
CREATE TABLE ingestion_warnings (
    -- Null: the token is unknown.
    team_id bigint,
    day date NOT NULL,
    type text NOT NULL,
    count bigint NOT NULL,
    sample jsonb NOT NULL DEFAULT '{}',
    last_seen_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE NULLS NOT DISTINCT (team_id, day, type)
);
