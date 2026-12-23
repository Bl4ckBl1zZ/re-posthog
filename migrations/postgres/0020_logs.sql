-- Settings for logs and traces. NULL: the default, or what was copied from PostHog.
CREATE TABLE logs_settings (
    team_id bigint PRIMARY KEY REFERENCES teams ON DELETE CASCADE,
    -- For what arrives from now on. Rows keep the date they got.
    retention_days integer CHECK (retention_days BETWEEN 1 AND 3650),
    traces_retention_days integer CHECK (traces_retention_days BETWEEN 1 AND 3650),
    -- Logs and spans in one day, UTC. More is refused with 429. NULL: no limit.
    daily_limit_mb bigint CHECK (daily_limit_mb >= 0),
    -- Attributes that link a log to a person or a session, besides the usual names.
    distinct_id_attribute_keys text[] NOT NULL DEFAULT '{}',
    session_id_attribute_keys text[] NOT NULL DEFAULT '{}',
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- Saved filters of the logs page and the traces page.
CREATE TABLE logs_views (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    product text NOT NULL CHECK (product IN ('logs', 'tracing')),
    short_id text NOT NULL,
    name text NOT NULL,
    filters jsonb NOT NULL DEFAULT '{}',
    columns jsonb,
    pinned boolean NOT NULL DEFAULT false,
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (team_id, product, short_id)
);
