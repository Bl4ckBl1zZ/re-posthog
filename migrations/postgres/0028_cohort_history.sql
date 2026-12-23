-- The warning is about a calculation that worked, such as a deleted action. A calculation
-- that somebody asked for waits a moment, and the pages show that too.
ALTER TABLE cohort_calculations
    ADD COLUMN requested_at timestamptz,
    ADD COLUMN warning text;

-- The last calculations of each cohort, for people who wonder why a number changed.
CREATE TABLE cohort_history (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    cohort_id bigint NOT NULL REFERENCES cohorts ON DELETE CASCADE,
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    finished_at timestamptz NOT NULL DEFAULT now(),
    duration_ms bigint NOT NULL,
    member_count bigint,
    error text
);
CREATE INDEX cohort_history_cohort ON cohort_history (cohort_id, team_id, id);
