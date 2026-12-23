-- Prompts that programs fetch by name. A change is a new row: versions stay readable.
CREATE TABLE ai_prompts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    name text NOT NULL,
    version integer NOT NULL CHECK (version > 0),
    -- Text, or a list of messages.
    prompt jsonb NOT NULL,
    description text,
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    archived_at timestamptz
);
-- An archived name can be used again.
CREATE UNIQUE INDEX ai_prompts_version ON ai_prompts (team_id, name, version) WHERE archived_at IS NULL;
