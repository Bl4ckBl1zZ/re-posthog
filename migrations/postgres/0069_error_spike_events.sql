-- The spikes that were found, so that the settings can show the last ones.
CREATE TABLE error_spike_events (
    id uuid PRIMARY KEY,
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    issue_id uuid NOT NULL REFERENCES error_issues ON DELETE CASCADE,
    detected_at timestamptz NOT NULL,
    -- The usual number in five minutes, and the one that was found.
    baseline double precision NOT NULL,
    current bigint NOT NULL
);
CREATE INDEX error_spike_events_newest ON error_spike_events (team_id, detected_at DESC);
CREATE INDEX error_spike_events_issue ON error_spike_events (issue_id);
