-- Until when the other side does not want requests: it answered 429 with Retry-After, which is
-- about all of them and not only about one event.
ALTER TABLE destinations ADD COLUMN paused_until timestamptz;
