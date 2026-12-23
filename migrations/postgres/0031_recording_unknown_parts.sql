-- Which parts of the file `unknown_since` is about, if it is only a part: start, end,
-- start, end. Rows that are lost later have a wait of their own.
ALTER TABLE recording_files ADD COLUMN unknown_parts bigint[] NOT NULL DEFAULT '{}';
