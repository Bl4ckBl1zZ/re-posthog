-- Prompts that programs fetch by name. A change is a new row: versions stay readable.
CREATE TABLE ai_prompts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    name text NOT NULL,
    version integer NOT NULL CHECK (version > 0),
    -- Text, or a list of messages.
    prompt jsonb NOT NULL,
    -- Model, temperature and the like. An object.
    config jsonb,
    description text,
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    archived_at timestamptz
);
-- An archived name can be used again.
CREATE UNIQUE INDEX ai_prompts_version ON ai_prompts (team_id, name, version) WHERE archived_at IS NULL;

-- Names for versions, such as `production`. Programs can fetch a prompt by them.
CREATE TABLE ai_prompt_labels (
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    prompt_name text NOT NULL,
    label text NOT NULL,
    prompt_id uuid NOT NULL REFERENCES ai_prompts ON DELETE CASCADE,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (team_id, prompt_name, label)
);
CREATE INDEX ai_prompt_labels_prompt ON ai_prompt_labels (prompt_id);
