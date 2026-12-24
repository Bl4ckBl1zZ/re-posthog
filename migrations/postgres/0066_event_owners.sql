-- Who to ask about an event, and the property whose value says most about each one of them.
ALTER TABLE event_definitions
    ADD COLUMN owner bigint REFERENCES users ON DELETE SET NULL,
    ADD COLUMN primary_property text;
