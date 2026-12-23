-- What members of an organisation may do, as in PostHog. The defaults are what was so before:
-- only administrators made projects and invited people, and nothing else was limited.
ALTER TABLE organizations
    ADD COLUMN members_can_create_projects boolean NOT NULL DEFAULT false,
    ADD COLUMN members_can_invite boolean NOT NULL DEFAULT false,
    ADD COLUMN members_can_use_personal_api_keys boolean NOT NULL DEFAULT true,
    ADD COLUMN members_can_see_org_members boolean NOT NULL DEFAULT true,
    ADD COLUMN allow_publicly_shared_resources boolean NOT NULL DEFAULT true,
    -- In lower case. Null: any address may join. An empty list lets nobody in: the migration
    -- makes one if PostHog asked for verified domains and had none.
    ADD COLUMN allowed_domains text[];

CREATE FUNCTION address_allowed(address text, domains text[]) RETURNS boolean
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $$ SELECT domains IS NULL OR lower(substring(address FROM '[^@]*$')) = ANY (domains) $$;

-- Teams whose links work for people without an account.
CREATE VIEW public_teams AS
    SELECT t.id
    FROM live_teams t
    JOIN organizations o ON o.id = t.organization_id
    WHERE o.allow_publicly_shared_resources;
