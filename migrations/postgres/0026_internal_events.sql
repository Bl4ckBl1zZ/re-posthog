-- Events of the server itself, such as a new error, are not in ClickHouse. So the delivery has what
-- is needed to send them: distinct_id and properties. It is deleted with the delivery after some days.
ALTER TABLE destination_deliveries ADD COLUMN event_data jsonb;
