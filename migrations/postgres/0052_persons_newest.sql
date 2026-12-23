-- The list of persons begins with those who were seen first most recently, as in PostHog.
-- Their ids do not have that order after a move, which stores everybody at once.
CREATE INDEX persons_newest ON persons (team_id, created_at DESC, id DESC);
