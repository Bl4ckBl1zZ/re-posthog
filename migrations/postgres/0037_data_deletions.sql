-- Deleting an organisation, a project or an environment with all its data. The rows stay
-- for a day, in which an instance admin can cancel it. The three columns do not depend on
-- each other: cancelling the deletion of an organisation does not bring back a project
-- that was deleted before it.
ALTER TABLE organizations ADD COLUMN deletion_requested_at timestamptz;
ALTER TABLE projects ADD COLUMN deletion_requested_at timestamptz;
ALTER TABLE teams ADD COLUMN deletion_requested_at timestamptz;

-- Jobs that read rows of all teams take only those of these.
CREATE VIEW live_teams AS
    SELECT t.id, t.project_id, p.organization_id
    FROM teams t
    JOIN projects p ON p.id = t.project_id
    JOIN organizations o ON o.id = p.organization_id
    WHERE t.deletion_requested_at IS NULL AND p.deletion_requested_at IS NULL
        AND o.deletion_requested_at IS NULL;

-- Stays as proof, so it refers to nothing, and names no person but by the id of the user.
CREATE TABLE data_deletions (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('organization', 'project', 'team')),
    -- Its id: a uuid for organisations, a number for the others.
    target text NOT NULL,
    name text NOT NULL,
    -- At the time of the request. More can be added when the job starts.
    project_ids bigint[] NOT NULL,
    team_ids bigint[] NOT NULL,
    requested_by bigint,
    requested_at timestamptz NOT NULL DEFAULT now(),
    due_at timestamptz NOT NULL,
    -- running: from here on it cannot be cancelled.
    state text NOT NULL DEFAULT 'waiting'
        CHECK (state IN ('waiting', 'running', 'done', 'cancelled')),
    started_at timestamptz,
    finished_at timestamptz,
    CHECK ((state IN ('done', 'cancelled')) = (finished_at IS NOT NULL))
);
CREATE UNIQUE INDEX data_deletions_open ON data_deletions (kind, target)
    WHERE state IN ('waiting', 'running');
