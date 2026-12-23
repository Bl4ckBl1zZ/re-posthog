-- True once an event of the environment was stored. Ingestion sets it, nothing resets it.
ALTER TABLE teams ADD COLUMN ingested_event boolean NOT NULL DEFAULT false;
