-- Insights, dashboards, links to them, and the home page.

ALTER TABLE insights
    -- false: only opened once, and not in lists.
    ADD COLUMN saved boolean NOT NULL DEFAULT true,
    ADD COLUMN last_modified_at timestamptz NOT NULL DEFAULT now(),
    ADD COLUMN last_modified_by bigint REFERENCES users ON DELETE SET NULL;
CREATE INDEX insights_recent ON insights (team_id, last_modified_at DESC) WHERE deleted_at IS NULL;

ALTER TABLE dashboards ADD COLUMN last_accessed_at timestamptz;

ALTER TABLE dashboard_tiles
    ADD COLUMN show_description boolean NOT NULL DEFAULT false,
    ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();

CREATE TABLE insight_views (
    insight_id bigint NOT NULL REFERENCES insights ON DELETE CASCADE,
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    viewed_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (insight_id, user_id)
);
CREATE INDEX insight_views_user ON insight_views (user_id, viewed_at DESC);

-- The last answer to each query of an insight, so that dashboards open at once, also
-- after a restart. Can be deleted at any time.
CREATE TABLE insight_results (
    -- The environment that was asked, not always the one that has the insight.
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    -- Hash of the query with its overrides.
    key bytea NOT NULL,
    answer jsonb NOT NULL,
    calculated_at timestamptz NOT NULL,
    PRIMARY KEY (team_id, key)
);
CREATE INDEX insight_results_age ON insight_results (calculated_at);

CREATE TABLE dashboard_templates (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    name text NOT NULL,
    description text NOT NULL DEFAULT '',
    tags text[] NOT NULL DEFAULT '{}',
    filters jsonb NOT NULL DEFAULT '{}',
    variables jsonb NOT NULL DEFAULT '[]',
    tiles jsonb NOT NULL DEFAULT '[]',
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX dashboard_templates_team ON dashboard_templates (team_id);
