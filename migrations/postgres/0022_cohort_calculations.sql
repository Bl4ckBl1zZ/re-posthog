-- The number of the calculation that was started last. Failed ones leave members behind
-- under their number, so it is never used twice.
ALTER TABLE cohort_calculations
    ADD COLUMN pending_version bigint NOT NULL DEFAULT 0,
    ADD COLUMN duration_ms bigint,
    ADD COLUMN last_error_at timestamptz,
    -- Of the last list of ids that was added to a static cohort.
    ADD COLUMN imported bigint,
    ADD COLUMN unmatched bigint;
UPDATE cohort_calculations SET pending_version = version;
