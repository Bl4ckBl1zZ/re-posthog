-- Tickets in other tools that belong to an issue.
CREATE TABLE error_issue_links (
    id uuid PRIMARY KEY,
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    issue_id uuid NOT NULL REFERENCES error_issues ON DELETE CASCADE,
    url text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (issue_id, url)
);
CREATE INDEX error_issue_links_team ON error_issue_links (team_id);
