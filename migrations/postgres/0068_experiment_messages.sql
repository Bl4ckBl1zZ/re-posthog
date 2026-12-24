-- Who gets a message when a metric of an experiment becomes significant, and the metrics
-- and variants that were told already: {"<metric>": ["<variant>"]}.
ALTER TABLE experiments
    ADD COLUMN notify_user_ids bigint[] NOT NULL DEFAULT '{}',
    ADD COLUMN told_significant jsonb NOT NULL DEFAULT '{}';
