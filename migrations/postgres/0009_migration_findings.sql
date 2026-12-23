-- Findings of the migration: what each unit of work has found, and what the operator
-- has accepted.

-- Sums over the parts below. They change together with a part, so that saving one unit
-- does not read those of all others.
ALTER TABLE migration_findings
    ADD COLUMN parts bigint NOT NULL DEFAULT 0,
    ADD COLUMN blockers bigint NOT NULL DEFAULT 0,
    ADD COLUMN warnings bigint NOT NULL DEFAULT 0,
    -- Parts that know only how many things they are about, not which ones.
    ADD COLUMN without_ids bigint NOT NULL DEFAULT 0,
    -- Which things: hashes of their ids, added up without sign modulo 2^64.
    ADD COLUMN ids numeric(20) NOT NULL DEFAULT 0;

-- The part of a finding that one unit has found. The unit is that of migration_units,
-- but a part stays when units are forgotten, until the step is done again.
CREATE TABLE migration_finding_parts (
    finding_id bigint NOT NULL REFERENCES migration_findings ON DELETE CASCADE,
    entity text NOT NULL,
    unit text NOT NULL,
    severity text NOT NULL CHECK (severity IN ('info', 'warning', 'blocker')),
    count bigint NOT NULL,
    ids numeric(20),
    PRIMARY KEY (finding_id, entity, unit)
);
CREATE INDEX migration_finding_parts_unit ON migration_finding_parts (entity, unit);

-- What a finding was about when the operator accepted it. The acceptance does not
-- cover other things, or something worse.
CREATE TABLE migration_acceptances (
    finding_id bigint PRIMARY KEY REFERENCES migration_findings ON DELETE CASCADE,
    severity text NOT NULL CHECK (severity IN ('info', 'warning', 'blocker')),
    count bigint NOT NULL,
    ids numeric(20)
);
