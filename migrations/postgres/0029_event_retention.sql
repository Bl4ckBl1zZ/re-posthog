-- Events older than this are deleted every day. Null: never. Not taken from PostHog's
-- `event_retention_months`, which has a value in every project without anyone's choice.
ALTER TABLE teams ADD COLUMN event_retention_days integer
    CHECK (event_retention_days BETWEEN 1 AND 36500);
