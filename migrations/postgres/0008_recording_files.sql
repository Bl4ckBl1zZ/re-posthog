-- Files with recordings that need attention. Most files are not in here.
CREATE TABLE recording_files (
    location text PRIMARY KEY,
    -- removed: rows that pointed into the file were deleted on purpose. A job erases
    --   what they pointed to.
    -- unknown: rows are missing, and nobody noted why. The database may have been
    --   lost, so what they pointed to is only erased after a long time.
    reason text NOT NULL CHECK (reason IN ('removed', 'unknown')),
    -- Since when there is something to do.
    since timestamptz NOT NULL DEFAULT now(),
    -- The last time that rows were deleted.
    changed_at timestamptz NOT NULL DEFAULT now(),
    -- Rows that should still point into it. Fewer mean that rows were lost.
    rows_left bigint NOT NULL DEFAULT 0
);
CREATE INDEX recording_files_since ON recording_files (since);

CREATE TABLE recording_storage (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    -- Also in a file in the store. If that has another one, no file is changed.
    installation_id uuid NOT NULL DEFAULT gen_random_uuid(),
    -- Time by which recordings expire. Follows the clock, but does not jump ahead.
    expiry_clock timestamptz NOT NULL DEFAULT now()
);
