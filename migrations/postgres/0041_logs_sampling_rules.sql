-- Rules that leave out logs or spans before they are stored, in PostHog's formats. The first
-- that fits decides, by priority and then by age.
CREATE TABLE logs_sampling_rules (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    name text NOT NULL,
    enabled boolean NOT NULL DEFAULT false,
    priority integer NOT NULL DEFAULT 0,
    rule_type text NOT NULL CHECK (rule_type IN ('severity_sampling', 'path_drop', 'rate_limit')),
    scope_service text,
    scope_path_pattern text,
    scope_attribute_filters jsonb NOT NULL DEFAULT '[]',
    config jsonb NOT NULL DEFAULT '{}',
    source text NOT NULL DEFAULT 'logs' CHECK (source IN ('logs', 'spans')),
    version integer NOT NULL DEFAULT 1,
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX logs_sampling_rules_team ON logs_sampling_rules (team_id, source, priority);
