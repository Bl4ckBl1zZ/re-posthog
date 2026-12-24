-- How many logs or spans each rule of `logs_sampling_rules` left out, by hour, for the list of
-- rules. Only the last two days are kept.
CREATE TABLE logs_rule_drops (
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    rule_id uuid NOT NULL REFERENCES logs_sampling_rules ON DELETE CASCADE,
    hour timestamptz NOT NULL,
    count bigint NOT NULL,
    PRIMARY KEY (rule_id, hour)
);
CREATE INDEX logs_rule_drops_team ON logs_rule_drops (team_id);
