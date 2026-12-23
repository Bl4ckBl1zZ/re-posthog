-- For the pages of one person or group, which are a few events among many. Events that are
-- stored already get the indexes when they are merged next, and are read without until then.
ALTER TABLE events
    ADD INDEX IF NOT EXISTS person_id_index person_id TYPE bloom_filter(0.01) GRANULARITY 1,
    ADD INDEX IF NOT EXISTS group_0_index group_0 TYPE bloom_filter(0.01) GRANULARITY 1,
    ADD INDEX IF NOT EXISTS group_1_index group_1 TYPE bloom_filter(0.01) GRANULARITY 1,
    ADD INDEX IF NOT EXISTS group_2_index group_2 TYPE bloom_filter(0.01) GRANULARITY 1,
    ADD INDEX IF NOT EXISTS group_3_index group_3 TYPE bloom_filter(0.01) GRANULARITY 1,
    ADD INDEX IF NOT EXISTS group_4_index group_4 TYPE bloom_filter(0.01) GRANULARITY 1;
