-- Who to ask about an event, and the property whose value says most about each one of them.
ALTER TABLE event_definitions
    ADD COLUMN owner bigint REFERENCES users ON DELETE SET NULL,
    ADD COLUMN primary_property text;

-- How many queries named an event on a day, for the last 30 days.
CREATE TABLE event_queries (
    event_definition_id uuid NOT NULL REFERENCES event_definitions ON DELETE CASCADE,
    day date NOT NULL,
    queries bigint NOT NULL,
    PRIMARY KEY (event_definition_id, day)
);
