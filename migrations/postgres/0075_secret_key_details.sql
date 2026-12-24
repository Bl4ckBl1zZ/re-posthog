-- Who made a secret key of an environment, until when it works, and when it last got a new
-- value. NULL for those from before: nobody knows, and they work without an end.
ALTER TABLE team_secret_keys
    ADD COLUMN created_by bigint REFERENCES users ON DELETE SET NULL,
    ADD COLUMN expires_at timestamptz,
    ADD COLUMN last_rolled_at timestamptz;
