-- What a flag was after each change, so that its history shows old and new values and an
-- earlier version can come back. Values stay out of activity_log, which more people can read.
-- Encrypted payloads are never in here.
CREATE TABLE feature_flag_versions (
    flag_id bigint NOT NULL REFERENCES feature_flags ON DELETE CASCADE,
    version integer NOT NULL,
    state jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (flag_id, version)
);

-- Who looks after an early access feature.
ALTER TABLE early_access_features
    ADD COLUMN assignee_id bigint REFERENCES users ON DELETE SET NULL;

-- Deleted early access features, so that a deletion can be undone. Apart from the others, so
-- that nothing that reads those has to know about it.
CREATE TABLE early_access_features_deleted (
    id uuid PRIMARY KEY,
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    -- The whole row.
    feature jsonb NOT NULL,
    -- Whether the flag was on for those who joined.
    enrolled boolean NOT NULL,
    deleted_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX early_access_features_deleted_team ON early_access_features_deleted (team_id);
