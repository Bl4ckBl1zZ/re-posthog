-- When an issue suddenly comes much more often than before.
ALTER TABLE error_issues ADD COLUMN spiked_at timestamptz;

-- A team without a row has the defaults.
CREATE TABLE error_spike_settings (
    team_id bigint PRIMARY KEY REFERENCES teams ON DELETE CASCADE,
    -- Times the usual number in five minutes.
    multiplier integer NOT NULL DEFAULT 10 CHECK (multiplier BETWEEN 1 AND 1000),
    -- Fewer in five minutes are never a spike.
    threshold integer NOT NULL DEFAULT 500 CHECK (threshold BETWEEN 1 AND 1000000),
    -- Time without another message about the issue.
    snooze_minutes integer NOT NULL DEFAULT 10 CHECK (snooze_minutes BETWEEN 5 AND 10080)
);
