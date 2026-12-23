-- How bad an issue is. Null: nobody said.
ALTER TABLE error_issues ADD COLUMN severity text
    CHECK (severity IN ('low', 'medium', 'high', 'critical'));

-- From PostHog. Its frames do not come again, so they would be deleted as old.
ALTER TABLE error_frames ADD COLUMN is_copied boolean NOT NULL DEFAULT false;
