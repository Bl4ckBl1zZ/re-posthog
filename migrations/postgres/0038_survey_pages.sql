-- Surveys on a page of their own, and responses that are spread over time.
ALTER TABLE surveys
    -- Whether other sites may show the page of an `external_survey` inside theirs.
    ADD COLUMN enable_iframe_embedding boolean NOT NULL DEFAULT false,
    -- At most `response_sampling_limit` responses in each interval, spread evenly over its
    -- days. PostHog's names.
    ADD COLUMN response_sampling_start_date timestamptz,
    ADD COLUMN response_sampling_interval_type text
        CHECK (response_sampling_interval_type IN ('day', 'week', 'month')),
    ADD COLUMN response_sampling_interval integer CHECK (response_sampling_interval > 0),
    ADD COLUMN response_sampling_limit integer CHECK (response_sampling_limit > 0),
    -- The day has enough responses. Until then nobody gets the survey.
    ADD COLUMN paused_until timestamptz;
