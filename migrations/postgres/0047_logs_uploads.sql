-- Uploads of logs and traces of the last hours, by their content. Somebody who got no answer
-- sends the same again, and it must not be stored twice. The first one counts: its place in
-- the disk log is kept, so that the same one is not a repeat of itself after a crash.
CREATE TABLE logs_uploads (
    -- What stores them, and the mirror, each come to an upload at their own time.
    reader text NOT NULL CHECK (reader IN ('store', 'mirror')),
    id uuid NOT NULL,
    log_offset bigint NOT NULL,
    received_at timestamptz NOT NULL,
    PRIMARY KEY (reader, id)
);
CREATE INDEX logs_uploads_received ON logs_uploads (reader, received_at);
