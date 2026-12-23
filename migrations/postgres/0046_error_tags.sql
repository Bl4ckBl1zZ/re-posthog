-- Tags of issues, and rules that give new issues a severity or a tag.

ALTER TABLE error_rules
    ADD COLUMN severity text CHECK (severity IN ('low', 'medium', 'high', 'critical')),
    ADD COLUMN tag text,
    DROP CONSTRAINT error_rules_kind_check,
    ADD CONSTRAINT error_rules_kind_check
        CHECK (kind IN ('grouping', 'suppression', 'assignment', 'severity', 'tag'));

CREATE TABLE error_issue_tags (
    issue_id uuid NOT NULL REFERENCES error_issues ON DELETE CASCADE,
    name text NOT NULL,
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    -- A person took it away. Rules do not bring it back.
    is_removed boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (issue_id, name)
);
CREATE INDEX error_issue_tags_name ON error_issue_tags (team_id, name);
