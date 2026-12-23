-- Says whether the members are still the same, so that they need not be written again.
ALTER TABLE cohort_calculations ADD COLUMN fingerprint bigint;
