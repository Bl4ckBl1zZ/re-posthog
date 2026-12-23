-- What people can try before everybody has it. The flag is on for those who joined.
CREATE TABLE early_access_features (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    flag_id bigint UNIQUE REFERENCES feature_flags ON DELETE CASCADE,
    name text NOT NULL CHECK (name <> ''),
    description text NOT NULL DEFAULT '',
    stage text NOT NULL CHECK (stage IN
        ('draft', 'concept', 'alpha', 'beta', 'general-availability', 'archived')),
    documentation_url text NOT NULL DEFAULT '',
    image_url text NOT NULL DEFAULT '',
    payload jsonb NOT NULL DEFAULT '{}',
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX early_access_features_team ON early_access_features (team_id);
