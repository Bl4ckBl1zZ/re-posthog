-- Surveys. The answers are events: `survey shown`, `survey sent`, `survey dismissed`.

CREATE TABLE surveys (
    id uuid PRIMARY KEY,
    team_id bigint NOT NULL REFERENCES teams ON DELETE CASCADE,
    name text NOT NULL CHECK (name <> ''),
    -- Notes for the team. SDKs never get them.
    description text NOT NULL DEFAULT '',
    type text NOT NULL DEFAULT 'popover',
    -- These are in PostHog's format, because SDKs read them. The actions in the
    -- conditions have only their ids here.
    questions jsonb,
    conditions jsonb,
    appearance jsonb,
    translations jsonb,
    base_language text NOT NULL DEFAULT 'en',
    form_content jsonb,
    linked_flag_id bigint REFERENCES feature_flags ON DELETE SET NULL,
    -- The next two belong to the survey, and are deleted with it.
    targeting_flag_id bigint REFERENCES feature_flags ON DELETE SET NULL,
    -- Leaves out who has answered or dismissed the survey.
    internal_targeting_flag_id bigint REFERENCES feature_flags ON DELETE SET NULL,
    linked_insight_id bigint REFERENCES insights ON DELETE SET NULL,
    schedule text DEFAULT 'once' CHECK (schedule IN ('once', 'recurring', 'always')),
    iteration_count integer,
    iteration_frequency_days integer,
    repeat_until_stopped boolean NOT NULL DEFAULT false,
    current_iteration integer,
    current_iteration_start_date timestamptz,
    enable_partial_responses boolean DEFAULT false,
    responses_limit integer CHECK (responses_limit > 0),
    start_date timestamptz,
    end_date timestamptz,
    -- When somebody last continued it after a stop.
    resumed_at timestamptz,
    archived boolean NOT NULL DEFAULT false,
    created_by bigint REFERENCES users ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (team_id, name)
);

-- Answers that are left out of the results.
CREATE TABLE survey_response_archives (
    team_id bigint NOT NULL,
    survey_id uuid NOT NULL REFERENCES surveys ON DELETE CASCADE,
    response_uuid uuid NOT NULL,
    archived_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (team_id, response_uuid)
);
CREATE INDEX survey_response_archives_survey ON survey_response_archives (survey_id);
