-- Not needed: a merge always writes the override of an id that had no person.
DROP TABLE personless_distinct_ids;

-- The highest version given to a row of a team. A transaction that changes persons,
-- distinct ids or groups takes a higher one for everything it writes, at least the
-- current time in microseconds. So versions also go up after the clock was set back,
-- and for rows that were deleted. Copied rows keep their much smaller versions.
CREATE TABLE person_versions (
    team_id bigint PRIMARY KEY,
    last_version bigint NOT NULL
);
INSERT INTO person_versions (team_id, last_version)
SELECT team_id, max(version) FROM (
    SELECT team_id, max(version) AS version FROM persons GROUP BY team_id
    UNION ALL
    SELECT team_id, max(version) FROM person_distinct_ids GROUP BY team_id
    UNION ALL
    SELECT team_id, max(version) FROM groups GROUP BY team_id
    UNION ALL
    SELECT (payload->>'team_id')::bigint, max((payload->>'version')::bigint)
    FROM person_outbox GROUP BY 1
) AS versions GROUP BY team_id;

-- The ids that a deleted person had, for the job that deletes the events. Only until
-- that is done: they can be e-mail addresses.
ALTER TABLE person_deletions ADD COLUMN distinct_ids text[] NOT NULL DEFAULT '{}';

-- Distinct ids that were deleted or split off here. An import from the old instance,
-- which does not know that, must not undo it. The id itself is not kept: the hash is
-- the first half of sha256('<team>:<distinct id>').
CREATE TABLE detached_distinct_ids (
    team_id bigint NOT NULL,
    id_hash bytea NOT NULL,
    deleted_at timestamptz,
    split_at timestamptz,
    PRIMARY KEY (team_id, id_hash)
);

-- Size of the text that is sent. The stored size says little: text that repeats is
-- compressed to a hundredth.
ALTER TABLE person_outbox
    ADD COLUMN bytes integer NOT NULL GENERATED ALWAYS AS (octet_length(payload::text)) STORED;

-- One row. `open_since` is set from the first `mirror` or `copy` until the cutover is
-- finished. Until then events with persons of the old instance still arrive, so
-- person_overrides are not folded into the events.
CREATE TABLE migration_state (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    open_since timestamptz
);
INSERT INTO migration_state DEFAULT VALUES;
