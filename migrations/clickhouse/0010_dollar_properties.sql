-- The user agent, as a column like those of 0003, and the other properties with a `$` in
-- front as JSON, as 0007 has those without. Left out are properties that have a column of
-- their own, large ones, ids that are different for each event, and settings of the SDK:
-- together they are most of the text, and nobody filters by them. Queries read those from
-- `properties`, so this list must stay equal to `LEFT_OUT` in crates/query/src/hogql/schema.rs.
ALTER TABLE events
    ADD COLUMN IF NOT EXISTS p_raw_user_agent Nullable(String)
        MATERIALIZED JSONExtract(properties, '$raw_user_agent', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_dollar String
        MATERIALIZED concat('{', arrayStringConcat(arrayMap(kv -> concat(toJSONString(kv.1), ':', kv.2),
            arrayFilter(kv -> startsWith(kv.1, '$') AND kv.1 NOT IN
            ('$current_url', '$pathname', '$host', '$referring_domain', '$browser', '$os',
             '$device_type', '$lib', '$screen_name', '$geoip_country_code',
             '$geoip_subdivision_1_code', '$geoip_city_name', '$browser_language', '$timezone',
             '$window_id', '$event_type', '$feature_flag', '$feature_flag_response',
             '$exception_fingerprint', '$exception_issue_id', '$ai_trace_id', '$ai_session_id',
             '$ai_parent_id', '$ai_model', '$ai_provider', '$ai_total_cost_usd',
             '$ai_input_tokens', '$ai_output_tokens', '$ai_latency', '$ai_is_error',
             '$prev_pageview_pathname', '$prev_pageview_duration', '$external_click_url',
             '$raw_user_agent',
             '$set', '$set_once', '$unset', '$elements', '$elements_chain',
             '$feature_flag_payloads', '$heatmap_data', '$snapshot_data', '$snapshot_items',
             '$web_vitals_LCP_event', '$web_vitals_INP_event', '$web_vitals_CLS_event',
             '$web_vitals_FCP_event', '$performance_raw', '$exception_list',
             '$exception_stack_trace_raw', '$exception_steps', '$ai_input', '$ai_output',
             '$ai_output_choices', '$ai_input_state', '$ai_output_state', '$ai_tools',
             '$ai_instructions', '$ai_model_parameters',
             '$insert_id', '$session_id', '$pageview_id', '$prev_pageview_id', '$device_id',
             '$time', '$sent_at', '$feature_flag_request_id',
             '$initialization_time', '$sdk_debug_extensions_init_time_ms',
             '$sdk_debug_extensions_init_method', '$lib_rate_limit_remaining_tokens',
             '$lib_custom_api_host', '$config_defaults', '$sdk_dist_channel',
             '$configured_session_timeout_ms', '$exception_capture_enabled_server_side',
             '$autocapture_disabled_server_side', '$web_vitals_enabled_server_side',
             '$dead_clicks_enabled_server_side', '$session_recording_network_payload_capture',
             '$session_recording_canvas_recording', '$recording_status',
             '$process_person_profile', '$groups'),
            JSONExtractKeysAndValuesRaw(properties))), ','), '}') CODEC(ZSTD(1));
