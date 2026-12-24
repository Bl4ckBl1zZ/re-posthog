-- Another content for some of the events: a list of `{"filters": {…}, "inputs": {…}}`. The first
-- whose filters match gives its inputs in place of those of the destination.
ALTER TABLE destinations ADD COLUMN mappings jsonb NOT NULL DEFAULT '[]';
-- "Until N events": how many of this kind there were since the one that was sent, with it.
ALTER TABLE destination_masks ADD COLUMN seen bigint NOT NULL DEFAULT 1;
