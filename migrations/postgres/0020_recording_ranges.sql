-- Which parts of a file belonged to rows that were deleted on purpose. What has no row
-- and is not in here may come from a lost database, and waits for 30 days.
CREATE TABLE recording_removed_ranges (
    location text NOT NULL,
    range_start bigint NOT NULL,
    range_end bigint NOT NULL,
    PRIMARY KEY (location, range_start)
);

DROP INDEX recording_files_since;
ALTER TABLE recording_files
    -- The first time that rows were deleted and their data not yet erased.
    ADD COLUMN removed_at timestamptz,
    -- When data without rows and without a reason was first seen.
    ADD COLUMN unknown_since timestamptz,
    -- Only a part of the file is unknown.
    ADD COLUMN is_partial boolean NOT NULL DEFAULT false;
UPDATE recording_files SET
    removed_at = CASE WHEN reason = 'removed' THEN since END,
    unknown_since = CASE WHEN reason = 'unknown' THEN since END;
ALTER TABLE recording_files
    DROP COLUMN reason, DROP COLUMN since, DROP COLUMN rows_left;

-- By the clock of the server, when `expiry_clock` last went on. Once an hour at most.
ALTER TABLE recording_storage ADD COLUMN clock_moved_at timestamptz;
