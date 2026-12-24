-- Columns, filters and order of a list, under a name. `context` says which list it is.
CREATE TABLE saved_views (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    context text NOT NULL,
    name text NOT NULL,
    columns jsonb NOT NULL DEFAULT '[]',
    filters jsonb NOT NULL DEFAULT '{}',
    order_by jsonb,
    -- Otherwise only its creator sees it.
    is_shared boolean NOT NULL DEFAULT false,
    created_by bigint REFERENCES users ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
-- A name stands for one view of the team, and for one of each person.
CREATE UNIQUE INDEX saved_views_shared ON saved_views (team_id, context, name) WHERE is_shared;
CREATE UNIQUE INDEX saved_views_own ON saved_views (team_id, context, created_by, name)
    WHERE NOT is_shared;
CREATE INDEX saved_views_creator ON saved_views (created_by);
