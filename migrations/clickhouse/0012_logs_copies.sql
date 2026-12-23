-- Rows that `migrate copy --logs` has brought from PostHog. Only these can be compared with
-- the source: those that came here directly have other ids there.
ALTER TABLE logs ADD COLUMN IF NOT EXISTS is_copy Bool DEFAULT false;
ALTER TABLE trace_spans ADD COLUMN IF NOT EXISTS is_copy Bool DEFAULT false;
