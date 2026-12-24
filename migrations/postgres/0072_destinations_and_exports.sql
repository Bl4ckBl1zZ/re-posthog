-- More about destinations and batch exports: how often one runs, numbers over time, times in
-- the zone of the people, and backfills that can be followed and stopped.

-- `{"by": "all" | "person" | "person_event", "seconds": 3600}`: one delivery in this time, or
-- until the end of the day in UTC if `seconds` is null. NULL: each event.
ALTER TABLE destinations ADD COLUMN masking jsonb;
-- What a destination with `masking` has had, until when others are left out.
CREATE TABLE destination_masks (
    destination_id uuid NOT NULL REFERENCES destinations ON DELETE CASCADE,
    key text NOT NULL,
    until timestamptz NOT NULL,
    PRIMARY KEY (destination_id, key)
);
CREATE INDEX destination_masks_until ON destination_masks (until);

-- NULL for those that were made before this, and for events of the server itself.
ALTER TABLE destination_deliveries ADD COLUMN distinct_id text;
-- To find those of a person who is erased. Empty at first, so it is made at once.
CREATE INDEX destination_deliveries_person ON destination_deliveries (distinct_id)
    WHERE distinct_id IS NOT NULL;

-- Deliveries are deleted after 7 days. Their numbers stay here, in hours of UTC. What is
-- still in `destination_deliveries` is not in here.
CREATE TABLE destination_hours (
    destination_id uuid NOT NULL REFERENCES destinations ON DELETE CASCADE,
    hour timestamptz NOT NULL,
    status text NOT NULL,
    count bigint NOT NULL,
    PRIMARY KEY (destination_id, hour, status)
);

ALTER TABLE batch_exports
    DROP CONSTRAINT batch_exports_interval_check,
    ADD CONSTRAINT batch_exports_interval_check CHECK (interval IN ('hour', 'day', 'week')),
    -- For days and weeks: when they begin. Those that exist stay at midnight in UTC.
    ADD COLUMN timezone text NOT NULL DEFAULT 'UTC',
    ADD COLUMN start_hour smallint NOT NULL DEFAULT 0 CHECK (start_hour BETWEEN 0 AND 23),
    -- 0 is Sunday.
    ADD COLUMN start_day smallint NOT NULL DEFAULT 0 CHECK (start_day BETWEEN 0 AND 6),
    ADD COLUMN ends_at timestamptz,
    -- Property filters in PostHog's format, as a list.
    ADD COLUMN filters jsonb NOT NULL DEFAULT '[]',
    -- NULL: what the format always had, zstd for Parquet and gzip for JSON lines.
    ADD COLUMN compression text,
    -- `AES256` or `aws:kms`, and the key for the second.
    ADD COLUMN encryption text CHECK (encryption IN ('AES256', 'aws:kms')),
    ADD COLUMN kms_key_id text;

-- Files of a past time that somebody asked for.
CREATE TABLE batch_export_backfills (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    export_id uuid NOT NULL REFERENCES batch_exports ON DELETE CASCADE,
    data_from timestamptz NOT NULL,
    data_to timestamptz NOT NULL,
    runs integer NOT NULL,
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    cancelled_at timestamptz
);
CREATE INDEX batch_export_backfills_export ON batch_export_backfills (export_id, id DESC);

ALTER TABLE batch_export_runs
    DROP CONSTRAINT batch_export_runs_status_check,
    ADD CONSTRAINT batch_export_runs_status_check
        CHECK (status IN ('waiting', 'running', 'done', 'failed', 'cancelled')),
    -- The last one that this run is a part of.
    ADD COLUMN backfill_id bigint REFERENCES batch_export_backfills ON DELETE SET NULL;
CREATE INDEX batch_export_runs_backfill ON batch_export_runs (backfill_id)
    WHERE backfill_id IS NOT NULL;
