-- The SQL of an insight each time it was saved, to compare and to bring back. An insight from
-- before has none until its next change, which then also keeps what was there.
CREATE TABLE insight_versions (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    insight_id bigint NOT NULL REFERENCES insights ON DELETE CASCADE,
    sql text NOT NULL,
    user_id bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX insight_versions_insight ON insight_versions (insight_id, id DESC);
