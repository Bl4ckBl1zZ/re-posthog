-- Scheduled changes that repeat, by an interval or a cron expression. `run_at` is the next
-- time. With either of them and without `is_recurring`, the schedule is paused.
ALTER TABLE scheduled_flag_changes
    ADD COLUMN is_recurring boolean NOT NULL DEFAULT false,
    ADD COLUMN recurrence_interval text
        CHECK (recurrence_interval IN ('daily', 'weekly', 'monthly', 'yearly')),
    ADD COLUMN cron_expression text,
    -- In which `cron_expression` is meant. Null: UTC.
    ADD COLUMN timezone text,
    ADD COLUMN end_date timestamptz,
    ADD COLUMN last_executed_at timestamptz;
