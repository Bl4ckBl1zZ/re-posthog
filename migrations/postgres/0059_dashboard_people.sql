-- What each person has of the dashboards for themselves.

-- The dashboard on their home page, in place of the one of the project. NULL: none.
CREATE TABLE home_dashboards (
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    dashboard_id bigint REFERENCES dashboards ON DELETE CASCADE,
    PRIMARY KEY (user_id, team_id)
);
CREATE INDEX home_dashboards_team ON home_dashboards (team_id);

-- When they opened a dashboard last.
CREATE TABLE dashboard_views (
    dashboard_id bigint NOT NULL REFERENCES dashboards ON DELETE CASCADE,
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    viewed_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (dashboard_id, user_id)
);
