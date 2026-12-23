-- Distinct ids whose events were deleted here while a migration is open, so that the copy
-- does not bring those events back. The ids themselves are not kept: the hash has a key
-- made from SECRET_KEY. Emptied when the migration is closed.
CREATE TABLE erased_distinct_ids (
    team_id bigint NOT NULL,
    id_hash bytea NOT NULL,
    -- Events up to this time are gone. The id can come back later.
    erased_at timestamptz NOT NULL,
    PRIMARY KEY (team_id, id_hash)
);
