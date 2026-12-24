-- Pictures, mails that somebody does not want, and more about members, invites and keys.
ALTER TABLE users
    -- Counts up with each new picture. Null: none.
    ADD COLUMN picture integer,
    ADD COLUMN last_login_at timestamptz;
ALTER TABLE organizations
    ADD COLUMN picture integer,
    -- For all members, above each page: {message, action: {label, url} or null}.
    ADD COLUMN member_notice jsonb;
ALTER TABLE projects
    ADD COLUMN picture integer,
    -- For grouping the list of projects.
    ADD COLUMN tags text[] NOT NULL DEFAULT '{}';

CREATE TABLE pictures (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    -- One of these three.
    user_id bigint UNIQUE REFERENCES users ON DELETE CASCADE,
    organization_id uuid UNIQUE REFERENCES organizations ON DELETE CASCADE,
    project_id bigint UNIQUE REFERENCES projects ON DELETE CASCADE,
    content_type text NOT NULL,
    data bytea NOT NULL,
    CHECK (num_nonnulls(user_id, organization_id, project_id) = 1)
);

ALTER TABLE sessions
    -- Of the last sign-in. Null for sessions from before this column.
    ADD COLUMN address text,
    -- `password`, `two_factor`, `invite` or `signup`.
    ADD COLUMN method text;

ALTER TABLE organization_invites
    ADD COLUMN name text NOT NULL DEFAULT '',
    ADD COLUMN message text NOT NULL DEFAULT '',
    -- From Secrets::seal with the purpose "invite:<id>". Only for links that were made to be
    -- passed on: one that went out by mail proves the address and is never shown.
    ADD COLUMN sealed_token bytea;
-- Projects that the person is added to when they accept.
CREATE TABLE organization_invite_projects (
    invite_id uuid NOT NULL REFERENCES organization_invites ON DELETE CASCADE,
    project_id bigint NOT NULL REFERENCES projects ON DELETE CASCADE,
    is_admin boolean NOT NULL DEFAULT false,
    PRIMARY KEY (invite_id, project_id)
);
CREATE INDEX organization_invite_projects_project ON organization_invite_projects (project_id);

ALTER TABLE personal_api_keys ADD COLUMN description text NOT NULL DEFAULT '';
