-- For the way back to PostHog after a cutover, and for another cutover after that.
-- `returned_at` is set from `migrate rollback --start` until the next cutover.
-- Until `return_until` what is deleted here is remembered in `erased_distinct_ids`, since the
-- clients can still go back and another copy can come. `forgotten_at` is set when that was
-- emptied, until an operator accepts it for the next copy of events.
ALTER TABLE migration_state
    ADD COLUMN closed_at timestamptz,
    ADD COLUMN returned_at timestamptz,
    ADD COLUMN return_until timestamptz,
    ADD COLUMN forgotten_at timestamptz;

-- Settings that were changed on both sides while the clients were back at PostHog: the
-- copy took the value from there, and this is what was here.
CREATE TABLE migration_replaced (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    replaced_at timestamptz NOT NULL DEFAULT now(),
    entity text NOT NULL,
    -- The row, and a name that a person knows it by.
    key text NOT NULL,
    name text NOT NULL,
    column_name text NOT NULL,
    -- Null for secrets, which are not kept.
    value jsonb
);

-- Events that `migrate rollback --send-events` has sent to the old instance. The mirror, if
-- it is switched on after that, would send those that are still in the log once more.
CREATE TABLE migration_sent_back (
    uuid uuid PRIMARY KEY
);
