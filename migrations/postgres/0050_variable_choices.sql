-- Variables with several values at once, and with choices that a query gives.
ALTER TABLE query_variables
    ADD COLUMN is_multi boolean NOT NULL DEFAULT false,
    ADD COLUMN values_query text;
