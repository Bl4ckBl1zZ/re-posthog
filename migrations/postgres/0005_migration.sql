-- Progress and findings of the migration from PostHog.

-- One row per piece of work, such as a table range or a day of events. Rows are
-- written to the target before the unit is marked done, so repeating a unit
-- must be harmless.
CREATE TABLE migration_units (
    source text NOT NULL,
    entity text NOT NULL,
    unit text NOT NULL,
    cursor jsonb,
    rows_read bigint NOT NULL DEFAULT 0,
    rows_written bigint NOT NULL DEFAULT 0,
    rows_skipped bigint NOT NULL DEFAULT 0,
    checksum numeric(20),
    completed_at timestamptz,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (source, entity, unit)
);

-- Everything skipped, unsupported or different. Never holds secret values.
CREATE TABLE migration_findings (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    source text NOT NULL,
    step text NOT NULL,
    severity text NOT NULL CHECK (severity IN ('info', 'warning', 'blocker')),
    entity text NOT NULL,
    item text NOT NULL DEFAULT '',
    reason text NOT NULL,
    count bigint NOT NULL DEFAULT 1,
    -- Set when the operator has accepted a difference.
    accepted_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (source, step, entity, item, reason)
);
