-- Destinations and batch exports.

CREATE TABLE destinations (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    name text NOT NULL,
    description text NOT NULL DEFAULT '',
    -- One of the templates in crates/destinations/src/templates.rs.
    template_id text NOT NULL,
    -- With PostHog's template language.
    inputs jsonb NOT NULL DEFAULT '{}',
    -- A JSON object from Secrets::seal_text with the purpose "destination:<id>".
    secret_inputs text,
    -- PostHog's format: events, actions, properties, filter_test_accounts.
    filters jsonb NOT NULL DEFAULT '{}',
    enabled boolean NOT NULL DEFAULT true,
    -- Why it was switched off by itself.
    disabled_reason text,
    -- Failed attempts since the last one that worked.
    failures integer NOT NULL DEFAULT 0,
    failing_since timestamptz,
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    deleted_at timestamptz
);
CREATE INDEX destinations_team ON destinations (team_id) WHERE deleted_at IS NULL;

-- One row per event and destination. The event itself stays in ClickHouse and is read
-- when it is sent. Finished rows are deleted after some days.
CREATE TABLE destination_deliveries (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    destination_id uuid NOT NULL REFERENCES destinations ON DELETE CASCADE,
    event_uuid uuid NOT NULL,
    event text NOT NULL,
    event_timestamp timestamptz NOT NULL,
    -- skipped: the event does not exist any more.
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'sent', 'failed', 'skipped')),
    attempts integer NOT NULL DEFAULT 0,
    next_at timestamptz NOT NULL DEFAULT now(),
    status_code integer,
    error text,
    duration_ms integer,
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    UNIQUE (destination_id, event_uuid)
);
CREATE INDEX destination_deliveries_waiting ON destination_deliveries (destination_id, next_at, id)
    WHERE status = 'pending';
CREATE INDEX destination_deliveries_newest ON destination_deliveries (destination_id, id DESC);
CREATE INDEX destination_deliveries_created ON destination_deliveries (created_at);

CREATE TABLE batch_exports (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    name text NOT NULL,
    interval text NOT NULL CHECK (interval IN ('hour', 'day')),
    format text NOT NULL CHECK (format IN ('parquet', 'jsonl')),
    bucket text NOT NULL,
    region text NOT NULL,
    endpoint text,
    prefix text NOT NULL DEFAULT '',
    -- A JSON object from Secrets::seal_text with the purpose "batch_export:<id>".
    credentials text NOT NULL,
    include_events text[] NOT NULL DEFAULT '{}',
    exclude_events text[] NOT NULL DEFAULT '{}',
    enabled boolean NOT NULL DEFAULT true,
    disabled_reason text,
    -- Everything received before this is exported, or has a run.
    exported_until timestamptz NOT NULL,
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    deleted_at timestamptz
);
CREATE INDEX batch_exports_team ON batch_exports (team_id) WHERE deleted_at IS NULL;

CREATE TABLE batch_export_runs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    export_id uuid NOT NULL REFERENCES batch_exports ON DELETE CASCADE,
    -- Of the time when events were received.
    data_from timestamptz NOT NULL,
    data_to timestamptz NOT NULL,
    status text NOT NULL DEFAULT 'waiting'
        CHECK (status IN ('waiting', 'running', 'done', 'failed')),
    attempts integer NOT NULL DEFAULT 0,
    rows bigint,
    bytes bigint,
    file text,
    error text,
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    UNIQUE (export_id, data_from, data_to)
);
