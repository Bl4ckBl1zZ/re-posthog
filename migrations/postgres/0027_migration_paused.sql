-- What `migrate copy` has switched off although it is on at the source: alerts,
-- subscriptions and destinations, which would send the same as the old instance.
-- `migrate cutover --finish` starts them.
CREATE TABLE migration_paused (
    -- The table.
    what text NOT NULL,
    id text NOT NULL,
    started_at timestamptz,
    PRIMARY KEY (what, id)
);
