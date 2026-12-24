-- Questions of `/mcp` that a person has answered, so that no answer counts twice. A question
-- that ended needs no row, so the nightly job deletes them.
CREATE TABLE mcp_confirmations (
    id uuid PRIMARY KEY,
    expires_at timestamptz NOT NULL
);
