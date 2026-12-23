-- Which disk log belongs to this database, so that a volume that is not mounted, or the
-- wrong one, is noticed instead of a new, empty log being made in its place.
CREATE TABLE disk_log (
    -- 'main'. Only tests have more than one.
    name text PRIMARY KEY,
    id text NOT NULL,
    -- By stream: how many records it had at least. One with fewer is an older copy.
    ends jsonb NOT NULL DEFAULT '{}',
    since timestamptz NOT NULL DEFAULT now()
);
