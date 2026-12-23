-- What was moved from PostHog and is off here: why, and what somebody has to do. It goes away
-- when the thing is switched on.
ALTER TABLE alerts ADD COLUMN moved_note text;
ALTER TABLE subscriptions ADD COLUMN moved_note text;
ALTER TABLE destinations ADD COLUMN moved_note text;
ALTER TABLE batch_exports ADD COLUMN moved_note text;
-- For what an earlier copy has written.
UPDATE destinations SET moved_note = 'It waits for the end of the migration, since the old instance still sends the same. `migrate cutover --finish` starts it.', disabled_reason = NULL
    WHERE disabled_reason = 'Waits for the end of the migration';
UPDATE batch_exports SET moved_note = 'It waits for the end of the migration, since the old instance still sends the same. `migrate cutover --finish` starts it.', disabled_reason = NULL
    WHERE disabled_reason = 'Waits for the end of the migration';
UPDATE destinations SET moved_note = disabled_reason, disabled_reason = NULL
    WHERE disabled_reason LIKE 'Copied from PostHog.%';
UPDATE batch_exports SET moved_note = disabled_reason, disabled_reason = NULL
    WHERE disabled_reason LIKE 'Copied from PostHog.%';

-- A channel in Slack that came from PostHog has no address yet. Its name is in `target_value`
-- or `host` until somebody enters one.
ALTER TABLE subscriptions DROP CONSTRAINT subscriptions_check1;
ALTER TABLE subscriptions ADD CONSTRAINT subscriptions_address CHECK (
    CASE target_type WHEN 'slack' THEN sealed_url IS NOT NULL OR NOT enabled
        ELSE sealed_url IS NULL END);
ALTER TABLE alert_destinations ALTER COLUMN sealed_url DROP NOT NULL;

-- What `migrate copy` leaves to people. `migrate cutover` prints it.
CREATE TABLE migration_todo (
    source text NOT NULL,
    entity text NOT NULL,
    -- At the source.
    id text NOT NULL,
    -- One sentence for all things of its kind.
    todo text NOT NULL,
    team_id bigint,
    name text NOT NULL,
    -- Such as the channel.
    detail text NOT NULL DEFAULT '',
    -- The run that has seen it last.
    run text NOT NULL,
    PRIMARY KEY (source, entity, id, todo)
);
