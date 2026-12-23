-- What a web experiment changes on the page, by variant, in PostHog's format.
ALTER TABLE experiments ADD COLUMN variants jsonb;

-- The result of a metric with all data up to the end of a day.
CREATE TABLE experiment_results (
    team_id bigint NOT NULL,
    experiment_id bigint NOT NULL,
    metric_uuid text NOT NULL,
    -- Of the metric and all settings that change its result.
    fingerprint text NOT NULL,
    -- In the time zone of the project.
    day date NOT NULL,
    -- The end of the data. Before the end of the day if it was calculated on that day.
    query_to timestamptz NOT NULL,
    result jsonb,
    error text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (experiment_id, metric_uuid, fingerprint, day),
    FOREIGN KEY (team_id, experiment_id) REFERENCES experiments (team_id, id) ON DELETE CASCADE
);

-- Somebody asked for all days of a metric.
CREATE TABLE experiment_result_runs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL,
    experiment_id bigint NOT NULL,
    metric_uuid text NOT NULL,
    fingerprint text NOT NULL,
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'in_progress', 'completed', 'failed', 'canceled')),
    last_day date,
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (team_id, experiment_id) REFERENCES experiments (team_id, id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX experiment_result_runs_active ON experiment_result_runs (experiment_id, metric_uuid)
    WHERE status IN ('pending', 'in_progress');
