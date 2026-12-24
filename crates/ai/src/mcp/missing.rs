//! Products of PostHog that this server does not have. Whoever asks for one of their tools or
//! addresses is told so, by name, instead of getting a bare "not found".

struct Product {
    name: &'static str,
    /// What the names of its tools begin with.
    tools: &'static [&'static str],
    /// What follows after the project in its addresses.
    paths: &'static [&'static str],
}

const fn product(
    name: &'static str,
    tools: &'static [&'static str],
    paths: &'static [&'static str],
) -> Product {
    Product { name, tools, paths }
}

/// A longer beginning of a name stands before a shorter one of another product.
const PRODUCTS: &[Product] = &[
    product(
        "notebooks",
        &["notebook", "reusable-"],
        &["notebooks", "notebook_widgets"],
    ),
    product(
        "workflows and e-mail campaigns",
        &["workflows-", "broadcasts-"],
        &[
            "hog_flows",
            "messaging",
            "messaging_templates",
            "transactional_email_log",
            "workflow_data_suggestions",
            "workflow_email_log",
            "workflow_imports",
            "workflow_sending_rules",
            "workflow_setup",
        ],
    ),
    product(
        "messaging",
        &[
            "message-",
            "messaging-",
            "opt-",
            "provider-",
            "supabase-",
            "suppressions-",
        ],
        &[
            "messaging_categories",
            "messaging_preferences",
            "messaging_provider_imports",
            "messaging_supabase_auth_emails",
            "messaging_suppressions",
        ],
    ),
    product(
        "the managed data warehouse",
        &["managed-warehouse-"],
        &["data_warehouse"],
    ),
    product("managed migrations", &["managed-migrations-"], &[]),
    product(
        "the data warehouse and its sources",
        &[
            "external-data-",
            "warehouse-",
            "view-",
            "saved-query-",
            "data-warehouse-",
        ],
        &[
            "external_data_destinations",
            "external_data_schemas",
            "external_data_sources",
            "saved_query_column_annotations",
            "warehouse_alerts",
            "warehouse_column_annotations",
            "warehouse_migrations",
            "warehouse_saved_queries",
            "warehouse_suggestions",
            "warehouse_tables",
        ],
    ),
    product("the data catalog", &["data-catalog-"], &["data_catalog"]),
    product(
        "checks of data quality",
        &["data-quality-"],
        &["data_quality_checks", "data_quality_runs"],
    ),
    product(
        "metrics",
        &["characterize-", "metric-", "metrics-", "query-metrics"],
        &["metrics"],
    ),
    product(
        "marketing analytics",
        &["marketing-", "query-marketing-"],
        &["marketing_analytics"],
    ),
    product(
        "analytics of MCP servers",
        &["mcp-analytics-", "query-mcp-"],
        &["mcp_analytics"],
    ),
    product(
        "a store of MCP servers",
        &["mcp-"],
        &["mcp_server_installations"],
    ),
    product(
        "engineering analytics",
        &["engineering-", "pr-"],
        &["engineering_analytics"],
    ),
    product(
        "customer analytics",
        &[
            "account-",
            "accounts-",
            "announcements-",
            "custom-",
            "customer-",
            "event-stream",
            "feature-request",
            "usage-",
        ],
        &[
            "account_notes",
            "account_relationship_definitions",
            "accounts",
            "announcements",
            "custom_property_definitions",
            "custom_property_sources",
            "customer_tasks",
            "event_streams",
            "feature_request_product_areas",
            "feature_requests",
        ],
    ),
    product(
        "signals, scouts and their inbox",
        &[
            "activity-",
            "anomaly-",
            "inbox-",
            "scout-",
            "self-driving-",
            "signals-",
        ],
        &["signals"],
    ),
    product(
        "tasks for coding agents",
        &["tasks-", "channel-", "task-"],
        &["task_channels", "tasks"],
    ),
    product("skills", &["skill-", "llma-skill-"], &["llm_skills"]),
    product(
        "evaluations of AI calls",
        &["llma-evaluation-", "llma-score-", "llma-offline-"],
        &[
            "evaluation_directories",
            "evaluation_runs",
            "evaluations",
            "ai_observability",
        ],
    ),
    product(
        "datasets of AI calls",
        &["llma-dataset-"],
        &["dataset_items", "datasets"],
    ),
    product(
        "clusters, reviews, provider keys and summaries of AI traces",
        &[
            "llma-clustering-",
            "llma-parser-",
            "llma-personal-",
            "llma-provider-",
            "llma-review-",
            "llma-summarization-",
            "llma-trace-review-",
        ],
        &["llm_analytics"],
    ),
    product("canvases", &["canvas-", "canvases-"], &["canvases"]),
    product("billing", &["billing-"], &["billing"]),
    product(
        "visibility in AI search (AEO)",
        &["aeo-"],
        &[
            "aeo_brands",
            "aeo_engines",
            "aeo_keywords",
            "aeo_prompts",
            "aeo_setup",
        ],
    ),
    product("automatic research", &["autoresearch-"], &["autoresearch"]),
    product(
        "support conversations",
        &["conversations-"],
        &["conversations"],
    ),
    product(
        "business knowledge",
        &["business-knowledge-"],
        &["business_knowledge"],
    ),
    product("a context layer", &["context-layer-"], &["context_layer"]),
    product(
        "API endpoints made from queries",
        &["endpoint-", "endpoints-"],
        &["endpoints"],
    ),
    product("code review", &["code-review-"], &["code_review"]),
    product("visual review", &["visual-review-"], &["visual_review"]),
    product("AI that watches recordings", &["vision-"], &["vision"]),
    product("Streamlit apps", &["streamlit-"], &["streamlit_apps"]),
    product("releases", &["release-", "releases-"], &["releases"]),
    product("field notes", &["field-notes-"], &["field_notes"]),
    product("a page for today", &["places-", "today-"], &["today"]),
    product("a managed reverse proxy", &["proxy-"], &["proxy_records"]),
    product("the set-up wizard", &["wizard-"], &["wizard"]),
    product(
        "integrations with other services",
        &["integration-", "integrations-", "posthog-connection-"],
        &["integrations", "posthog_connections"],
    ),
    product(
        "rules of access for single objects",
        &["access-control-"],
        &[],
    ),
    product("roles", &["role-", "roles-"], &["roles"]),
    product(
        "approvals of changes",
        &["approval-", "change-request"],
        &["approval_policies", "change_requests"],
    ),
    product(
        "sign-in with an identity provider",
        &["identity-provider-"],
        &["identity_provider_configs"],
    ),
    product(
        "apps of an organization that use OAuth",
        &["oauth-applications-"],
        &["oauth_applications"],
    ),
    product(
        "dashboards across projects",
        &["cross-project-"],
        &["cross_project_dashboards"],
    ),
    product("saved heatmaps", &["heatmaps-saved-"], &["saved"]),
    product(
        "widgets on dashboards",
        &["dashboard-widget"],
        &["dashboard_v2"],
    ),
    product(
        "checks of the health of a project",
        &["health-issues-"],
        &["health_issues"],
    ),
    product(
        "changes to the look of the app",
        &["ui-customization-"],
        &["ui_customization"],
    ),
    product("uploaded images", &["media-"], &["uploaded_media"]),
    product(
        "alerts of the platform",
        &["platform-alerts-", "error-tracking-platform-"],
        &["platform_alerts"],
    ),
    product(
        "cohorts in real time",
        &["cohorts-realtime-", "cohorts-set-realtime"],
        &["realtime_cohorts"],
    ),
    product(
        "exports as a file",
        &["file-download-"],
        &["file_download_batch_exports"],
    ),
    product("a search in PostHog's documentation", &["docs-search"], &[]),
    product(
        "feedback to PostHog",
        &["agent-feedback", "debug-mcp-"],
        &[],
    ),
];

/// The product of a tool with this name.
pub fn tool(name: &str) -> Option<&'static str> {
    let mut all = PRODUCTS.iter();
    let found = all.find(|one| one.tools.iter().any(|start| name.starts_with(start)));
    found.map(|one| one.name)
}

/// The product of an address, by the part after its project or organisation.
pub fn path(part: &str) -> Option<&'static str> {
    let found = PRODUCTS.iter().find(|one| one.paths.contains(&part));
    found.map(|one| one.name)
}

/// The same for a whole address after its project or organisation, also where we have the
/// product but not this part of it. `docs/compat/mcp.md` says why.
pub fn address(parts: &[&str]) -> Option<&'static str> {
    match parts {
        ["projects", _, part, ..] if part.starts_with("access_control") => {
            Some("rules of access for single objects")
        }
        ["events_retention_setting", ..] => {
            Some("a time to keep events for a whole organization, only one for each project")
        }
        ["dashboards", "widget_catalog"] | ["dashboards", _, "run_widgets"] => {
            Some("widgets on dashboards")
        }
        ["groups_types", _, "metrics", ..] => Some("customer analytics"),
        ["heatmaps", ..] => Some("heatmaps"),
        ["web_analytics_bot_rules", ..] => {
            Some("rules of your own for bots, only a list for everybody")
        }
        ["web_analytics_path_cleaning_suggestions", ..]
        | ["subscriptions", "summaries"]
        | ["surveys", _, "summarize_responses"] => Some("texts that an AI of its own writes"),
        ["error_tracking", "bypass_rules", ..] => {
            Some("a rate limit for errors that a rule could pass by")
        }
        ["error_tracking", "recommendations", ..] => Some("advice on the setup of error tracking"),
        ["error_tracking", "external_references", ..] => {
            Some("connections to issue trackers, only links in issues")
        }
        ["experiments", _, "flag_cleanup_task"] => Some("tasks for coding agents"),
        ["experiments", _, "migrate"] => Some("a way to turn old metrics into new ones"),
        [
            "hog_functions",
            _,
            "discard_draft" | "revisions" | "publish",
            ..,
        ]
        | ["hog_functions", "rearrange"] => Some("versions, drafts and an order of destinations"),
        ["insights", _, "explanations", ..] => Some("stored explanations of charts"),
        [
            "comments",
            _,
            "send_to_slack" | "link_slack_thread" | "unlink_slack_thread",
        ]
        | ["comments", "link_slack_thread"] => Some("an app for Slack, only incoming webhooks"),
        ["mcp_tools", "docs_search"] => Some("a search in PostHog's documentation"),
        [first, ..] => path(first),
        [] => None,
    }
}

/// The product that a search was about.
pub(super) fn word(words: &str) -> Option<&'static str> {
    let words = words.to_lowercase();
    let mut words = words.split(|letter: char| !letter.is_alphanumeric());
    words.find_map(|word| {
        let word = word.trim_end_matches('s');
        let mut all = PRODUCTS.iter();
        let found = all.find(|one| {
            let mut own = one.name.split(' ');
            word.len() > 3 && own.any(|own| own.trim_end_matches('s') == word)
        });
        found.map(|one| one.name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_product() {
        assert_eq!(tool("notebooks-list"), Some("notebooks"));
        assert_eq!(tool("llma-evaluation-run"), Some("evaluations of AI calls"));
        assert_eq!(tool("llma-prompt-get"), None);
        assert_eq!(tool("feature-request-list"), Some("customer analytics"));
        assert_eq!(path("hog_flows"), Some("workflows and e-mail campaigns"));
        assert_eq!(path("insights"), None);
        assert_eq!(address(&["insights", "5"]), None);
        assert_eq!(address(&["heatmaps", "events"]), Some("heatmaps"));
        assert_eq!(
            address(&["dashboards", "5", "run_widgets"]),
            Some("widgets on dashboards")
        );
        assert_eq!(address(&["hog_functions", "5", "logs"]), None);
        assert_eq!(address(&["billing", "usage"]), Some("billing"));
        assert_eq!(word("list Notebook"), Some("notebooks"));
        assert_eq!(word("survey"), None);
    }

    #[test]
    fn has_none_of_our_own_tools() {
        for listed in crate::mcp::catalogue::Catalogue::new(&serde_json::Value::Null).all() {
            assert_eq!(tool(listed.tool.name), None, "{}", listed.tool.name);
        }
    }
}
