-- What comes along from PostHog for each person and organisation.
ALTER TABLE users
    -- Their second factor was a passkey, which does not work here. With a session they get into
    -- no organisation until they have set up an authenticator app, which turns this off.
    ADD COLUMN second_factor_due boolean NOT NULL DEFAULT false;
ALTER TABLE organizations
    -- What new environments start with.
    ADD COLUMN default_anonymize_ips boolean NOT NULL DEFAULT false;
