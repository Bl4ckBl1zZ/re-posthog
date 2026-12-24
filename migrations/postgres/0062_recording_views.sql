-- Who has watched which recording, so that the list can show and hide them.
CREATE TABLE recording_views (
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    session_id text NOT NULL,
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    viewed_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (team_id, session_id, user_id)
);
-- The watch history of a person, the newest first.
CREATE INDEX recording_views_newest ON recording_views (team_id, user_id, viewed_at DESC);
-- For the cascade when a user is deleted.
CREATE INDEX recording_views_user ON recording_views (user_id);

ALTER TABLE recording_playlists
    ADD COLUMN pinned boolean NOT NULL DEFAULT false,
    -- Missing for those that were not changed since there is this column.
    ADD COLUMN updated_at timestamptz;
