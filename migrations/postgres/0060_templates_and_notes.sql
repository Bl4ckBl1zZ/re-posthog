-- Who can use a template: its project, or all projects of the organisation.
ALTER TABLE dashboard_templates
    ADD COLUMN scope text NOT NULL DEFAULT 'team' CHECK (scope IN ('team', 'organization'));

-- A note that was deleted can be brought back for 30 days.
ALTER TABLE annotations
    ADD COLUMN deleted_at timestamptz;
