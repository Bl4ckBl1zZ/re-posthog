-- Buttons and widgets on dashboards, and groups of tiles.
ALTER TABLE dashboards
    -- Space between tiles, and the groups by key: title, colour, closed or not.
    ADD COLUMN customization jsonb NOT NULL DEFAULT '{}';

ALTER TABLE dashboard_tiles
    -- url, text, placement, style
    ADD COLUMN button jsonb,
    -- widget_type, name, description, config
    ADD COLUMN widget jsonb,
    -- Tiles with the same key belong together.
    ADD COLUMN group_key text;
ALTER TABLE dashboard_tiles
    DROP CONSTRAINT dashboard_tiles_check,
    ADD CONSTRAINT dashboard_tiles_content
        CHECK (num_nonnulls(insight_id, text_body, button, widget) = 1);

ALTER TABLE dashboard_templates ADD COLUMN customization jsonb NOT NULL DEFAULT '{}';
