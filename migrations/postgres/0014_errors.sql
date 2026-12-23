-- Error tracking. An event has a fingerprint, and a fingerprint belongs to one issue.

CREATE TABLE error_issues (
    id uuid PRIMARY KEY,
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    name text NOT NULL DEFAULT '',
    description text NOT NULL DEFAULT '',
    status text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'resolved', 'suppressed')),
    assignee_id bigint REFERENCES users ON DELETE SET NULL,
    first_seen timestamptz NOT NULL DEFAULT now(),
    resolved_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX error_issues_team ON error_issues (team_id, status);

CREATE TABLE error_fingerprints (
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    fingerprint text NOT NULL,
    issue_id uuid NOT NULL REFERENCES error_issues ON DELETE CASCADE,
    -- Merged or split: events that are stored already can name another issue.
    is_moved boolean NOT NULL DEFAULT false,
    first_seen timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (team_id, fingerprint)
);
CREATE INDEX error_fingerprints_issue ON error_fingerprints (issue_id);
CREATE INDEX error_fingerprints_moved ON error_fingerprints (team_id) WHERE is_moved;

-- For old links.
CREATE TABLE error_merged_issues (
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    id uuid NOT NULL,
    into_id uuid NOT NULL REFERENCES error_issues ON DELETE CASCADE,
    PRIMARY KEY (team_id, id)
);
CREATE INDEX error_merged_issues_into ON error_merged_issues (into_id);

CREATE TABLE error_rules (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('grouping', 'suppression', 'assignment')),
    -- A property group, as in PostHog.
    filters jsonb NOT NULL,
    description text NOT NULL DEFAULT '',
    assignee_id bigint REFERENCES users ON DELETE SET NULL,
    -- Only for suppression: the part of the events that is dropped.
    sampling_rate double precision NOT NULL DEFAULT 1 CHECK (sampling_rate BETWEEN 0 AND 1),
    order_key integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX error_rules_team ON error_rules (team_id, kind, order_key);

CREATE TABLE error_releases (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    hash_id text NOT NULL,
    version text NOT NULL,
    project text NOT NULL,
    metadata jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (team_id, hash_id)
);

-- Source maps and other symbols, by chunk id or by the address of the script.
CREATE TABLE error_symbol_sets (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    ref text NOT NULL,
    release_id uuid REFERENCES error_releases ON DELETE SET NULL,
    -- Key in the file store. A changed file gets another key.
    file_key text,
    size bigint NOT NULL DEFAULT 0,
    -- NULL: the upload is not finished, or there is no file.
    content_hash text,
    failure_reason text,
    -- Loaded from the address of the script, not uploaded.
    is_fetched boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    last_used timestamptz NOT NULL DEFAULT now(),
    UNIQUE (team_id, ref)
);
CREATE INDEX error_symbol_sets_file ON error_symbol_sets (file_key);
CREATE INDEX error_symbol_sets_release ON error_symbol_sets (release_id);

-- The code around a frame, which the event does not have.
CREATE TABLE error_frames (
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    raw_id text NOT NULL,
    contents jsonb NOT NULL,
    context jsonb,
    seen_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (team_id, raw_id)
);
CREATE INDEX error_frames_seen ON error_frames (seen_at);
