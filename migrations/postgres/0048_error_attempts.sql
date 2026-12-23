-- Exceptions that the server works on. What is still here after a restart was there when it
-- ended, so an exception that ends it is found and stored as it came.

CREATE TABLE error_attempts (
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    event uuid NOT NULL,
    -- The first of a batch, for all of it.
    is_batch boolean NOT NULL,
    tries integer NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (team_id, event, is_batch)
);
