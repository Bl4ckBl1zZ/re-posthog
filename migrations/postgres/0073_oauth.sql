-- Apps that people connect by signing in, with OAuth 2.1. All clients are public ones: none
-- has a secret. Codes and tokens are only stored as hashes.
CREATE TABLE oauth_clients (
    -- `app_...` for those that registered. Otherwise the address of the document with its
    -- metadata.
    id text PRIMARY KEY,
    name text NOT NULL,
    uri text,
    redirect_uris text[] NOT NULL,
    is_document boolean NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    -- When the document was read.
    checked_at timestamptz NOT NULL DEFAULT now(),
    -- When somebody last allowed it something.
    used_at timestamptz
);
-- Anybody can register, so only the newest of those that nobody has connected are kept.
CREATE INDEX oauth_clients_waiting ON oauth_clients (created_at)
    WHERE used_at IS NULL AND NOT is_document;

-- What a person allowed an app. Deleting it ends all of its tokens.
CREATE TABLE oauth_grants (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    client_id text NOT NULL REFERENCES oauth_clients ON DELETE CASCADE,
    redirect_uri text NOT NULL,
    scopes text[] NOT NULL,
    -- Null: no limit. An empty list allows nothing.
    scoped_teams bigint[],
    scoped_organizations uuid[],
    -- For tools that are not told a project.
    default_team bigint REFERENCES teams ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz
);
CREATE INDEX oauth_grants_user ON oauth_grants (user_id);
CREATE INDEX oauth_grants_client ON oauth_grants (client_id);
CREATE INDEX oauth_grants_default_team ON oauth_grants (default_team);

CREATE TABLE oauth_codes (
    code_hash text PRIMARY KEY,
    grant_id uuid NOT NULL REFERENCES oauth_grants ON DELETE CASCADE,
    -- SHA-256 of the verifier, as PKCE has it.
    challenge text NOT NULL,
    expires_at timestamptz NOT NULL,
    used_at timestamptz
);
CREATE INDEX oauth_codes_grant ON oauth_codes (grant_id);

CREATE TABLE oauth_tokens (
    token_hash text PRIMARY KEY,
    grant_id uuid NOT NULL REFERENCES oauth_grants ON DELETE CASCADE,
    is_refresh boolean NOT NULL,
    -- Null: all of the grant.
    scopes text[],
    expires_at timestamptz NOT NULL,
    -- Of a refresh token, which works once. It stays until it expires, to notice a thief.
    used_at timestamptz
);
CREATE INDEX oauth_tokens_grant ON oauth_tokens (grant_id);
CREATE INDEX oauth_tokens_expiry ON oauth_tokens (expires_at);
