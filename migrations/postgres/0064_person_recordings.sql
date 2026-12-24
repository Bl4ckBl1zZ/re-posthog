-- The deletion of a person can include the recordings of the person. The distinct ids of
-- the row stay until both jobs are done with them.
ALTER TABLE person_deletions
    ADD COLUMN delete_recordings boolean NOT NULL DEFAULT false,
    ADD COLUMN recordings_deleted_at timestamptz;
