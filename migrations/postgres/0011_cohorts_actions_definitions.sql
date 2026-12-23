-- A cohort of the results of a query, and what a calculation is doing.
ALTER TABLE cohorts ADD COLUMN query jsonb;
ALTER TABLE cohort_calculations
    ADD COLUMN started_at timestamptz,
    ADD COLUMN errors integer NOT NULL DEFAULT 0;

ALTER TABLE actions ADD COLUMN pinned_at timestamptz;

ALTER TABLE annotations
    ADD COLUMN updated_at timestamptz NOT NULL DEFAULT now(),
    ADD COLUMN emoji text,
    ADD COLUMN hidden boolean NOT NULL DEFAULT false;
CREATE INDEX annotations_dashboard ON annotations (dashboard_id);
CREATE INDEX annotations_insight ON annotations (insight_id);

-- For "events with this property", which the primary key cannot answer.
CREATE INDEX event_properties_property ON event_properties (project_id, property);
