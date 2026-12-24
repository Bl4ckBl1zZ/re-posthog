-- What people write to each other about an insight, a flag, a recording and so on.
CREATE TABLE comments (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    -- The environment in which it was written. All of the project show it.
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    -- Kind of the thing, with the names of the activity log, such as `Insight`.
    scope text NOT NULL,
    item_id text NOT NULL,
    -- The moment in a recording that it is about.
    item_time timestamptz,
    content text NOT NULL,
    -- The first comment of the thread that this one answers.
    source_comment uuid REFERENCES comments ON DELETE CASCADE,
    is_task boolean NOT NULL DEFAULT false,
    completed_at timestamptz,
    completed_by bigint REFERENCES users ON DELETE SET NULL,
    created_by bigint REFERENCES users ON DELETE SET NULL,
    -- Goes up with each change of the text.
    version integer NOT NULL DEFAULT 0,
    -- Ids of users.
    mentions bigint[] NOT NULL DEFAULT '{}',
    -- Set instead of deleting the row, so that it can be brought back.
    deleted_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX comments_item ON comments (team_id, scope, item_id, created_at DESC);
CREATE INDEX comments_thread ON comments (source_comment);
CREATE INDEX comments_created_by ON comments (created_by);
CREATE INDEX comments_completed_by ON comments (completed_by);

CREATE TABLE comment_reactions (
    comment_id uuid NOT NULL REFERENCES comments ON DELETE CASCADE,
    user_id bigint NOT NULL REFERENCES users ON DELETE CASCADE,
    emoji text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (comment_id, user_id, emoji)
);
CREATE INDEX comment_reactions_user ON comment_reactions (user_id);
