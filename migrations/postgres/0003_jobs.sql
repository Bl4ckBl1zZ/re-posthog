-- Background jobs and schedules.

CREATE TABLE jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind text NOT NULL,
    payload jsonb NOT NULL DEFAULT '{}',
    -- At most one waiting job per kind and key. While one runs, another can wait, so
    -- that a trigger during the run is not lost. The two never run together.
    -- Enqueue with ON CONFLICT ... DO UPDATE and not DO NOTHING: only the lock on the
    -- waiting job stops a worker from taking it before the new data is committed.
    -- A running job that has to be retried while another waits ends as failed, and
    -- the waiting one does the work.
    unique_key text,
    state text NOT NULL DEFAULT 'ready'
        CHECK (state IN ('ready', 'running', 'done', 'failed')),
    run_at timestamptz NOT NULL DEFAULT now(),
    attempt integer NOT NULL DEFAULT 0,
    max_attempts integer NOT NULL DEFAULT 10 CHECK (max_attempts > 0),
    -- While running: another worker may take the job after this time.
    locked_until timestamptz,
    last_error text,
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    CHECK ((state = 'running') = (locked_until IS NOT NULL)),
    CHECK ((state IN ('done', 'failed')) = (finished_at IS NOT NULL))
);
-- By kind, so that many waiting jobs of one kind do not slow down the others.
CREATE INDEX jobs_ready ON jobs (kind, run_at, id) WHERE state = 'ready';
CREATE INDEX jobs_running ON jobs (locked_until) WHERE state = 'running';
CREATE INDEX jobs_finished ON jobs (finished_at) WHERE state IN ('done', 'failed');
CREATE UNIQUE INDEX jobs_unique ON jobs (kind, unique_key) WHERE state = 'ready';

CREATE TABLE schedules (
    name text PRIMARY KEY,
    kind text NOT NULL,
    payload jsonb NOT NULL DEFAULT '{}',
    every interval NOT NULL CHECK (every > interval '0'),
    next_run_at timestamptz NOT NULL DEFAULT now()
);
