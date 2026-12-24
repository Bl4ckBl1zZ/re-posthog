# PostHog's MCP tools

All 1405 tools of PostHog's own MCP server at commit `91bf421c3992`, against our API, and whether our own
`/mcp` has a tool of the same name. How our server works is in [ai.md](../ai.md).

The table comes from comparing each address in the source of the tools with
the addresses in the source of our crates and with the translations in `crates/api/src/compat`.
`tools/test/posthog-mcp.ts` calls the tools that only read, and its report counts more than this table.

| State | Tools | |
|---|---|---|
| works | 231 | Every address that the tool asks is in our API. Not all fields were compared |
| fixed | 104 | At least one address is translated to ours |
| no product | 1035 | We do not have the product. The answer is 404 with the code `product_not_available` and its name |
| not here | 35 | We have the product, or nearly, but not this part of it, and the table says why. The answer is the same as for a missing product |

473 of the tools are behind a feature flag of PostHog's own, marked with \*. Their server does not show them without it.
315 tools have the same name in our `/mcp`.

`tools/test/posthog-mcp.ts` called every tool that only reads, on 24 December 2026, on made-up data. **None failed**:

| | Tools | Called | Work | Nothing to show | No such product |
|---|---|---|---|---|---|
| PostHog's server on our API | 893 | 468 | 156 | 26 | 286 |
| Our own `/mcp` | 182 | 181 | 154 | 27 | 0 |

"Nothing to show" is a clear 404 for an id that the check made up. Those that write or delete were not called.

## access control

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `access-control-default-objects-list` | no product: rules of access for single objects |  | `GET …/projects/{id}/access_control_default_objects/` |
| `access-control-default-properties-list` | no product: rules of access for single objects |  | `GET …/projects/{id}/access_control_default_properties/` |
| `access-control-default-rule-set-execute` | no product: rules of access for single objects |  | `PUT …/projects/{id}/access_control_default_rules/` |
| `access-control-default-rule-set-prepare` | no product: rules of access for single objects |  | by its own code |
| `access-control-defaults-get` | no product: rules of access for single objects |  | `GET …/projects/{id}/access_control_defaults/` |
| `access-control-member-objects-list` | no product: rules of access for single objects |  | `GET …/projects/{id}/access_control_member_objects/` |
| `access-control-member-properties-list` | no product: rules of access for single objects |  | `GET …/projects/{id}/access_control_member_properties/` |
| `access-control-member-rule-set-execute` | no product: rules of access for single objects |  | `PUT …/projects/{id}/access_control_member_rules/` |
| `access-control-member-rule-set-prepare` | no product: rules of access for single objects |  | by its own code |
| `access-control-members-list` | no product: rules of access for single objects |  | `GET …/projects/{id}/access_control_members/` |
| `access-control-role-objects-list` | no product: rules of access for single objects |  | `GET …/projects/{id}/access_control_role_objects/` |
| `access-control-role-properties-list` | no product: rules of access for single objects |  | `GET …/projects/{id}/access_control_role_properties/` |
| `access-control-role-rule-set-execute` | no product: rules of access for single objects |  | `PUT …/projects/{id}/access_control_role_rules/` |
| `access-control-role-rule-set-prepare` | no product: rules of access for single objects |  | by its own code |
| `access-control-roles-list` | no product: rules of access for single objects |  | `GET …/projects/{id}/access_control_roles/` |

## actions

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `action-create` | works | yes | `POST …/actions/` |
| `action-delete` | works | yes | `PATCH …/actions/{id}/` |
| `action-get` | works | yes | `GET …/actions/{id}/` |
| `action-update` | works | yes | `PATCH …/actions/{id}/` |
| `actions-get-all` | works | yes | `GET …/actions/` |

## aeo

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `aeo-brands-create` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_brands/` |
| `aeo-brands-detail-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_brands/{id}/detail/` |
| `aeo-brands-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_brands/{id}/` |
| `aeo-brands-list` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_brands/` |
| `aeo-brands-update` \* | no product: visibility in AI search (AEO) |  | `PATCH …/aeo_brands/{id}/` |
| `aeo-engines-list` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_engines/` |
| `aeo-engines-update` \* | no product: visibility in AI search (AEO) |  | `PATCH …/aeo_engines/{id}/` |
| `aeo-keywords-create` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_keywords/` |
| `aeo-keywords-delete` \* | no product: visibility in AI search (AEO) |  | `DELETE …/aeo_keywords/{id}/` |
| `aeo-keywords-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_keywords/{id}/` |
| `aeo-keywords-list` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_keywords/` |
| `aeo-keywords-modifiers-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_keywords/modifiers/` |
| `aeo-keywords-report-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_keywords/report/` |
| `aeo-keywords-suggest` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_keywords/suggest/` |
| `aeo-keywords-suggestion-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_keywords/suggest/{job_id}/` |
| `aeo-prompts-archive` \* | no product: visibility in AI search (AEO) |  | `DELETE …/aeo_prompts/{id}/` |
| `aeo-prompts-check-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/{id}/checks/{check_id}/` |
| `aeo-prompts-checks-list` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/{id}/checks/` |
| `aeo-prompts-citations-list` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/citations/` |
| `aeo-prompts-create-dashboard` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_prompts/create_dashboard/` |
| `aeo-prompts-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/{id}/` |
| `aeo-prompts-head-to-head-prompts-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/head_to_head_prompts/` |
| `aeo-prompts-import` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_prompts/bulk_import/` |
| `aeo-prompts-list` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/` |
| `aeo-prompts-movers-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/movers/` |
| `aeo-prompts-overview-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/overview/` |
| `aeo-prompts-rankings-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/rankings/` |
| `aeo-prompts-search-detail-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/search_detail/` |
| `aeo-prompts-set-topic` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_prompts/bulk_set_topic/` |
| `aeo-prompts-stats-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/{id}/stats/` |
| `aeo-prompts-suggest` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_prompts/suggest/` |
| `aeo-prompts-suggestion-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/suggest/{job_id}/` |
| `aeo-prompts-topic-brand-prompts-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/topic_brand_prompts/` |
| `aeo-prompts-topics-list` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/topics/` |
| `aeo-prompts-topics-merge` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_prompts/topics/merge/` |
| `aeo-prompts-topics-remove` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_prompts/topics/remove/` |
| `aeo-prompts-topics-rename` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_prompts/topics/rename/` |
| `aeo-prompts-update` \* | no product: visibility in AI search (AEO) |  | `PATCH …/aeo_prompts/{id}/` |
| `aeo-prompts-versions-list` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_prompts/{id}/versions/` |
| `aeo-setup-cancel` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_setup/{id}/cancel/` |
| `aeo-setup-context-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_setup/context/` |
| `aeo-setup-get` \* | no product: visibility in AI search (AEO) |  | `GET …/aeo_setup/{id}/` |
| `aeo-setup-reset` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_setup/reset/` |
| `aeo-setup-start` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_setup/` |
| `aeo-setup-stop-checks` \* | no product: visibility in AI search (AEO) |  | `POST …/aeo_setup/stop_checks/` |

## alerts

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `alert-create` | works | yes | `POST …/alerts/` |
| `alert-delete` | works | yes | `DELETE …/alerts/{id}/` |
| `alert-destinations-create` | works | yes | `POST …/alerts/{id}/destinations/` |
| `alert-destinations-delete` | works | yes | `POST …/alerts/{id}/destinations/delete/` |
| `alert-get` | works | yes | `GET …/alerts/{id}/` |
| `alert-simulate` | works | yes | `POST …/alerts/simulate/` |
| `alert-update` | works | yes | `PATCH …/alerts/{id}/` |
| `alerts-list` | works | yes | `GET …/alerts/` |

## alerts platform

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `platform-alerts-create` \* | no product: alerts of the platform |  | `POST …/platform_alerts/` |
| `platform-alerts-destroy` \* | no product: alerts of the platform |  | `DELETE …/platform_alerts/{id}/` |
| `platform-alerts-list` \* | no product: alerts of the platform |  | `GET …/platform_alerts/` |
| `platform-alerts-partial-update` \* | no product: alerts of the platform |  | `PATCH …/platform_alerts/{id}/` |
| `platform-alerts-retrieve` \* | no product: alerts of the platform |  | `GET …/platform_alerts/{id}/` |
| `warehouse-alerts-destinations-create` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_alerts/{id}/destinations/` |
| `warehouse-alerts-destinations-delete` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_alerts/{id}/destinations/delete/` |
| `warehouse-alerts-destinations-list` \* | no product: the data warehouse and its sources |  | `GET …/warehouse_alerts/{id}/destinations/` |

## annotations

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `annotation-create` | works | yes | `POST …/annotations/` |
| `annotation-delete` | works | yes | `PATCH …/annotations/{id}/` |
| `annotation-retrieve` | works | yes | `GET …/annotations/{id}/` |
| `annotations-list` | works | yes | `GET …/annotations/` |
| `annotations-partial-update` | works | yes | `PATCH …/annotations/{id}/` |
| `change-feed-list` | fixed | yes | `GET …/change_feed/` |

## autoresearch

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `autoresearch-create` \* | no product: automatic research |  | `POST …/autoresearch/` |
| `autoresearch-limits-partial-update` \* | no product: automatic research |  | `PATCH …/autoresearch/limits/` |
| `autoresearch-list` \* | no product: automatic research |  | `GET …/autoresearch/` |
| `autoresearch-materialize-features` \* | no product: automatic research |  | `POST …/autoresearch/{pipeline_id}/training_runs/{id}/materialize-features/` |
| `autoresearch-models-list` \* | no product: automatic research |  | `GET …/autoresearch/{pipeline_id}/models/` |
| `autoresearch-models-retrieve` \* | no product: automatic research |  | `GET …/autoresearch/{pipeline_id}/models/{id}/` |
| `autoresearch-online-performance-retrieve` \* | no product: automatic research |  | `GET …/autoresearch/{id}/online_performance/` |
| `autoresearch-partial-update` \* | no product: automatic research |  | `PATCH …/autoresearch/{id}/` |
| `autoresearch-resolve-template-create` \* | no product: automatic research |  | `POST …/autoresearch/resolve-template/` |
| `autoresearch-retrieve` \* | no product: automatic research |  | `GET …/autoresearch/{id}/` |
| `autoresearch-runs-list` \* | no product: automatic research |  | `GET …/autoresearch/{pipeline_id}/runs/` |
| `autoresearch-score-create` \* | no product: automatic research |  | `POST …/autoresearch/{id}/score/` |
| `autoresearch-suggestions-create` \* | no product: automatic research |  | `POST …/autoresearch/{pipeline_id}/suggestions/` |
| `autoresearch-suggestions-list` \* | no product: automatic research |  | `GET …/autoresearch/{pipeline_id}/suggestions/` |
| `autoresearch-suggestions-respond` \* | no product: automatic research |  | `POST …/autoresearch/{pipeline_id}/suggestions/{id}/respond/` |
| `autoresearch-train-create` \* | no product: automatic research |  | `POST …/autoresearch/{id}/train/` |
| `autoresearch-training-runs-artifacts-get-create` \* | no product: automatic research |  | `POST …/autoresearch/{pipeline_id}/training_runs/{id}/artifacts/get/` |
| `autoresearch-training-runs-artifacts-retrieve` \* | no product: automatic research |  | `GET …/autoresearch/{pipeline_id}/training_runs/{id}/artifacts/` |
| `autoresearch-training-runs-artifacts-upload-create` \* | no product: automatic research |  | `POST …/autoresearch/{pipeline_id}/training_runs/{id}/artifacts/upload/` |
| `autoresearch-training-runs-complete-create` \* | no product: automatic research |  | `POST …/autoresearch/{pipeline_id}/training_runs/{id}/complete/` |
| `autoresearch-training-runs-create` \* | no product: automatic research |  | `POST …/autoresearch/{pipeline_id}/training_runs/` |
| `autoresearch-training-runs-history` \* | no product: automatic research |  | `GET …/autoresearch/{pipeline_id}/training_runs/history/` |
| `autoresearch-training-runs-iterations-create` \* | no product: automatic research |  | `POST …/autoresearch/{pipeline_id}/training_runs/{id}/iterations/` |
| `autoresearch-training-runs-list` \* | no product: automatic research |  | `GET …/autoresearch/{pipeline_id}/training_runs/` |
| `autoresearch-validate-create` \* | no product: automatic research |  | `POST …/autoresearch/validate/` |

## batch exports

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `batch-export-create` | works | yes | `POST …/batch_exports/` |
| `batch-export-delete` | works | yes | `DELETE …/batch_exports/{id}/` |
| `batch-export-get` | works | yes | `GET …/batch_exports/{id}/` |
| `batch-export-update` | works | yes | `PATCH …/batch_exports/{id}/` |
| `batch-exports-list` | works | yes | `GET …/batch_exports/` |
| `file-download-batch-exports-cancel-create` | no product: exports as a file |  | `POST …/file_download_batch_exports/{id}/cancel/` |
| `file-download-batch-exports-count-rows-create` | no product: exports as a file |  | `POST …/file_download_batch_exports/count_rows/` |
| `file-download-batch-exports-create` | no product: exports as a file |  | `POST …/file_download_batch_exports/` |
| `file-download-batch-exports-retrieve` | no product: exports as a file |  | `GET …/file_download_batch_exports/{id}/` |

## billing

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `billing-features-get` \* | no product: billing |  | `GET …/billing/features/` |
| `billing-forecast-get` \* | no product: billing |  | `GET …/billing/forecast/` |
| `billing-limits-get` \* | no product: billing |  | `GET …/billing/limits/` |
| `billing-overview-get` | no product: billing |  | `GET /api/billing/` |
| `billing-product-get` \* | no product: billing |  | `GET …/billing/products/{product_key}/` |
| `billing-products-summary-get` \* | no product: billing |  | `GET …/billing/products/summary/` |
| `billing-project-features-get` \* | no product: billing |  | `GET …/billing/features/` |
| `billing-project-products-summary-get` \* | no product: billing |  | `GET …/billing/products/summary/` |
| `billing-project-spend-timeseries-get` \* | no product: billing |  | `GET …/billing/spend/timeseries/` |
| `billing-project-usage-status-get` \* | no product: billing |  | `GET …/billing/usage/status/` |
| `billing-project-usage-summary-get` \* | no product: billing |  | `GET …/billing/usage/` |
| `billing-project-usage-timeseries-get` \* | no product: billing |  | `GET …/billing/usage/timeseries/` |
| `billing-projects-list` \* | no product: billing |  | `GET …/billing/projects/` |
| `billing-self-build-cost-get` \* | no product: billing |  | `POST …/billing/self_build_cost/` |
| `billing-spend-get` | no product: billing |  | `GET /api/billing/spend/` |
| `billing-spend-summary-get` \* | no product: billing |  | `GET …/billing/spend/` |
| `billing-spend-timeseries-get` \* | no product: billing |  | `GET …/billing/spend/timeseries/` |
| `billing-subscription-get` \* | no product: billing |  | `GET …/billing/subscription/` |
| `billing-usage-get` | no product: billing |  | `GET /api/billing/usage/` |
| `billing-usage-status-get` \* | no product: billing |  | `GET …/billing/usage/status/` |
| `billing-usage-summary-get` \* | no product: billing |  | `GET …/billing/usage/` |
| `billing-usage-timeseries-get` \* | no product: billing |  | `GET …/billing/usage/timeseries/` |

## business knowledge

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `business-knowledge-document-window-retrieve` | no product: business knowledge |  | `GET …/business_knowledge/documents/{id}/window/` |
| `business-knowledge-documents-search` | no product: business knowledge |  | `GET …/business_knowledge/documents/search/` |
| `business-knowledge-libraries-create` | no product: business knowledge |  | `POST …/business_knowledge/libraries/` |
| `business-knowledge-libraries-destroy` | no product: business knowledge |  | `DELETE …/business_knowledge/libraries/{id}/` |
| `business-knowledge-libraries-list` | no product: business knowledge |  | `GET …/business_knowledge/libraries/` |
| `business-knowledge-libraries-partial-update` | no product: business knowledge |  | `PATCH …/business_knowledge/libraries/{id}/` |
| `business-knowledge-libraries-retrieve` | no product: business knowledge |  | `GET …/business_knowledge/libraries/{id}/` |
| `business-knowledge-repositories-file-retrieve` | no product: business knowledge |  | `GET …/business_knowledge/repositories/file/` |
| `business-knowledge-repositories-search` | no product: business knowledge |  | `GET …/business_knowledge/repositories/search/` |
| `business-knowledge-sources-list` | no product: business knowledge |  | `GET …/business_knowledge/sources/` |
| `business-knowledge-sources-partial-update` | no product: business knowledge |  | `PATCH …/business_knowledge/sources/{id}/` |
| `business-knowledge-sources-retrieve` | no product: business knowledge |  | `GET …/business_knowledge/sources/{id}/` |
| `business-knowledge-sources-text-create` | no product: business knowledge |  | `POST …/business_knowledge/sources/` |
| `business-knowledge-sources-url-create` | no product: business knowledge |  | `POST …/business_knowledge/sources/` |

## canvas

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `canvas-builds-retrieve` \* | no product: canvases |  | `GET …/canvases/{id}/builds/` |
| `canvas-comments-list` \* | no product: canvases |  | `GET …/canvases/{id}/comments/` |
| `canvas-comments-retrieve` \* | no product: canvases |  | `GET …/canvases/{id}/comments/{root_comment_id}/` |
| `canvas-connectors-retrieve` \* | no product: canvases |  | `GET …/canvases/connectors/` |
| `canvas-create` \* | no product: canvases |  | `POST …/canvases/` |
| `canvas-draft-create` \* | no product: canvases |  | `POST …/canvases/{id}/draft/` |
| `canvas-drafts-retrieve` \* | no product: canvases |  | `GET …/canvases/{id}/drafts/` |
| `canvas-edit-create` \* | no product: canvases |  | `POST …/canvases/{id}/edit/` |
| `canvas-layout-get` \* | no product: canvases |  | `GET …/canvases/{id}/layout/` |
| `canvas-layout-patch` \* | no product: canvases |  | `POST …/canvases/{id}/layout/patch/` |
| `canvas-layout-publish` \* | no product: canvases |  | `POST …/canvases/{id}/layout/publish/` |
| `canvas-list` \* | no product: canvases |  | `GET …/canvases/` |
| `canvas-move` \* | no product: canvases |  | `PATCH …/canvases/{id}/` |
| `canvas-promote-create` \* | no product: canvases |  | `POST …/canvases/{id}/promote/` |
| `canvas-publish-create` \* | no product: canvases |  | `POST …/canvases/{id}/publish/` |
| `canvas-publish-current-version` \* | no product: canvases |  | `POST …/canvases/{id}/publish-current-version/` |
| `canvas-source-retrieve` \* | no product: canvases |  | `GET …/canvases/{id}/source/` |
| `canvas-state-retrieve` \* | no product: canvases |  | `GET …/canvases/{id}/state/` |
| `canvas-state-set` \* | no product: canvases |  | `POST …/canvases/{id}/state/set/` |
| `canvas-state-value-retrieve` \* | no product: canvases |  | `GET …/canvases/{id}/state/value/` |
| `canvas-validate-create` \* | no product: canvases |  | `POST …/canvases/{id}/validate/` |

## code review

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `code-review-approvals-digests-list` \* | no product: code review |  | `GET …/code_review/approvals/digests/` |
| `code-review-approvals-project-settings-get` \* | no product: code review |  | `GET …/code_review/approvals/project_settings/` |
| `code-review-approvals-project-settings-update` \* | no product: code review |  | `PATCH …/code_review/approvals/project_settings/` |
| `code-review-approvals-pull-requests-get` \* | no product: code review |  | `GET …/code_review/approvals/pull_requests/{id}/` |
| `code-review-approvals-pull-requests-list` \* | no product: code review |  | `GET …/code_review/approvals/pull_requests/` |
| `code-review-approvals-repositories-delete` \* | no product: code review |  | `DELETE …/code_review/approvals/repositories/{id}/` |
| `code-review-approvals-repositories-get` \* | no product: code review |  | `GET …/code_review/approvals/repositories/{id}/` |
| `code-review-approvals-repositories-list` \* | no product: code review |  | `GET …/code_review/approvals/repositories/` |
| `code-review-approvals-repositories-update` \* | no product: code review |  | `PATCH …/code_review/approvals/repositories/{id}/` |
| `code-review-approvals-reviewer-routing-get` \* | no product: code review |  | `GET …/code_review/approvals/reviewer_routing/{id}/` |
| `code-review-approvals-reviewer-routing-list` \* | no product: code review |  | `GET …/code_review/approvals/reviewer_routing/` |
| `code-review-approvals-runs-create` \* | no product: code review |  | `POST …/code_review/approvals/runs/` |
| `code-review-approvals-runs-get` \* | no product: code review |  | `GET …/code_review/approvals/runs/{id}/` |
| `code-review-approvals-runs-list` \* | no product: code review |  | `GET …/code_review/approvals/runs/` |
| `code-review-reviews-get` \* | no product: code review |  | `GET …/code_review/reviews/{id}/` |
| `code-review-reviews-list` \* | no product: code review |  | `GET …/code_review/reviews/` |
| `code-review-reviews-pr-status` \* | no product: code review |  | `GET …/code_review/reviews/pr_status/` |
| `code-review-reviews-trigger` \* | no product: code review |  | `POST …/code_review/reviews/trigger/` |

## cohorts

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `cohorts-add-persons-to-static-cohort-partial-update` | works | yes | `PATCH …/cohorts/{id}/add_persons_to_static_cohort/` |
| `cohorts-create` | works | yes | `POST …/cohorts/` |
| `cohorts-list` | works | yes | `GET …/cohorts/` |
| `cohorts-partial-update` | works | yes | `PATCH …/cohorts/{id}/` |
| `cohorts-realtime-join-execute` | no product: cohorts in real time |  | `POST …/realtime_cohorts/join/` |
| `cohorts-realtime-join-prepare` | no product: cohorts in real time |  | by its own code |
| `cohorts-retrieve` | works | yes | `GET …/cohorts/{id}/` |
| `cohorts-rm-person-from-static-cohort-partial-update` | works | yes | `PATCH …/cohorts/{id}/remove_person_from_static_cohort/` |
| `cohorts-set-realtime` | no product: cohorts in real time |  | `POST …/cohorts/{id}/realtime/` |

## context layer

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `context-wiki-channel-resolve` \* | no product: a context layer |  | `GET …/context_layer/agent/channel-pages/{channel_id}/` |
| `context-wiki-page-retrieve` \* | no product: a context layer |  | `GET …/context_layer/agent/pages/` |
| `context-wiki-page-update` \* | no product: a context layer |  | `PUT …/context_layer/agent/pages/` |
| `task-context-wiki-channel-resolve` \* | no product: tasks for coding agents |  | `GET …/context_layer/agent/channel-pages/{channel_id}/` |
| `task-context-wiki-page-propose` \* | no product: tasks for coding agents |  | `POST …/context_layer/agent/proposals/` |
| `task-context-wiki-page-retrieve` \* | no product: tasks for coding agents |  | `GET …/context_layer/agent/pages/` |
| `task-context-wiki-page-update` \* | no product: tasks for coding agents |  | `PUT …/context_layer/agent/pages/` |

## conversations

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `conversations-macros-list` | no product: support conversations |  | `GET …/conversations/macros/` |
| `conversations-macros-retrieve` | no product: support conversations |  | `GET …/conversations/macros/{id}/` |
| `conversations-tickets-compose-create` | no product: support conversations |  | `POST …/conversations/tickets/compose/` |
| `conversations-tickets-list` | no product: support conversations |  | `GET …/conversations/tickets/` |
| `conversations-tickets-messages-retrieve` | no product: support conversations |  | `GET …/conversations/tickets/{id}/messages/` |
| `conversations-tickets-notes-create` \* | no product: support conversations |  | `POST …/conversations/tickets/{id}/notes/` |
| `conversations-tickets-notes-destroy` | no product: support conversations |  | `DELETE …/conversations/tickets/{id}/notes/{message_id}/` |
| `conversations-tickets-notes-partial-update` | no product: support conversations |  | `PATCH …/conversations/tickets/{id}/notes/{message_id}/` |
| `conversations-tickets-reply-create` | no product: support conversations |  | `POST …/conversations/tickets/{id}/reply/` |
| `conversations-tickets-retrieve` | no product: support conversations |  | `GET …/conversations/tickets/{id}/` |
| `conversations-tickets-tags-list` | no product: support conversations |  | `GET …/conversations/tickets/tags/` |
| `conversations-tickets-update` | no product: support conversations |  | `PATCH …/conversations/tickets/{id}/` |
| `conversations-views-create` | no product: support conversations |  | `POST …/conversations/views/` |
| `conversations-views-list` | no product: support conversations |  | `GET …/conversations/views/` |
| `conversations-views-retrieve` | no product: support conversations |  | `GET …/conversations/views/{short_id}/` |
| `conversations-views-update` | no product: support conversations |  | `PATCH …/conversations/views/{short_id}/` |

## core

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `domains-list` | fixed |  | `GET …/domains/` |
| `file-system-list` | fixed | yes | `GET …/file_system/` |
| `file-system-most-viewed-list` | fixed | yes | `GET …/file_system/most_viewed/` |
| `file-system-move` | fixed | yes | `POST …/file_system/{id}/move/` |
| `identity-provider-configs-create-execute` | no product: sign-in with an identity provider |  | `POST …/identity_provider_configs/` |
| `identity-provider-configs-create-prepare` | no product: sign-in with an identity provider |  | by its own code |
| `identity-provider-configs-destroy-execute` | no product: sign-in with an identity provider |  | `DELETE …/identity_provider_configs/{id}/` |
| `identity-provider-configs-destroy-prepare` | no product: sign-in with an identity provider |  | by its own code |
| `identity-provider-configs-list` | no product: sign-in with an identity provider |  | `GET …/identity_provider_configs/` |
| `identity-provider-configs-partial-update-execute` | no product: sign-in with an identity provider |  | `PATCH …/identity_provider_configs/{id}/` |
| `identity-provider-configs-partial-update-prepare` | no product: sign-in with an identity provider |  | by its own code |
| `identity-provider-configs-retrieve` | no product: sign-in with an identity provider |  | `GET …/identity_provider_configs/{id}/` |
| `identity-provider-configs-scim-token-create-execute` | no product: sign-in with an identity provider |  | `POST …/identity_provider_configs/{id}/scim/token/` |
| `identity-provider-configs-scim-token-create-prepare` | no product: sign-in with an identity provider |  | by its own code |
| `media-image-upload-complete` | no product: uploaded images |  | `POST …/uploaded_media/{id}/complete_upload/` |
| `media-image-upload-start` | no product: uploaded images |  | `POST …/uploaded_media/start_upload/` |
| `media-images-list` | no product: uploaded images |  | `GET …/uploaded_media/` |
| `oauth-applications-list` | no product: apps of an organization that use OAuth |  | `GET …/oauth_applications/` |
| `products-enable` | fixed | yes | `POST …/product_enablement/` |
| `project-create` | works | yes | `POST …/projects/` |
| `project-get` | fixed | yes | `GET …/projects/{id}/` |
| `project-settings-update` | fixed | yes | `PATCH …/projects/{id}/` |
| `user-get` | works | yes | `GET /api/users/{uuid}/` |
| `user-settings-update` | works |  | `PATCH /api/users/{uuid}/` |

## cross project dashboards

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `cross-project-dashboard-tiles-list` \* | no product: dashboards across projects |  | `GET …/cross_project_dashboards/{dashboard_id}/tiles/` |
| `cross-project-dashboards-get` \* | no product: dashboards across projects |  | `GET …/cross_project_dashboards/{id}/` |
| `cross-project-dashboards-list` \* | no product: dashboards across projects |  | `GET …/cross_project_dashboards/` |

## customer analytics

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `account-notes-list` \* | no product: customer analytics |  | `GET …/account_notes/` |
| `account-relationship-definitions-create` \* | no product: customer analytics |  | `POST …/account_relationship_definitions/` |
| `account-relationship-definitions-destroy` \* | no product: customer analytics |  | `DELETE …/account_relationship_definitions/{id}/` |
| `account-relationship-definitions-list` \* | no product: customer analytics |  | `GET …/account_relationship_definitions/` |
| `account-relationship-definitions-partial-update` \* | no product: customer analytics |  | `PATCH …/account_relationship_definitions/{id}/` |
| `account-relationship-definitions-retrieve` \* | no product: customer analytics |  | `GET …/account_relationship_definitions/{id}/` |
| `accounts-create` \* | no product: customer analytics |  | `POST …/accounts/` |
| `accounts-custom-property-values-create` \* | no product: customer analytics |  | `POST …/accounts/{account_id}/custom_property_values/` |
| `accounts-custom-property-values-history` \* | no product: customer analytics |  | `GET …/accounts/{account_id}/custom_property_values/history/` |
| `accounts-custom-property-values-list` \* | no product: customer analytics |  | `GET …/accounts/{account_id}/custom_property_values/` |
| `accounts-destroy` \* | no product: customer analytics |  | `DELETE …/accounts/{id}/` |
| `accounts-list` \* | no product: customer analytics |  | `GET …/accounts/` |
| `accounts-meetings-list` \* | no product: customer analytics |  | `GET …/accounts/{id}/meetings/` |
| `accounts-notebooks-create` \* | no product: customer analytics |  | `POST …/accounts/{account_id}/notebooks/` |
| `accounts-notebooks-destroy` \* | no product: customer analytics |  | `DELETE …/accounts/{account_id}/notebooks/{short_id}/` |
| `accounts-notebooks-list` \* | no product: customer analytics |  | `GET …/accounts/{account_id}/notebooks/` |
| `accounts-notebooks-partial-update` \* | no product: customer analytics |  | `PATCH …/accounts/{account_id}/notebooks/{short_id}/` |
| `accounts-notebooks-retrieve` \* | no product: customer analytics |  | `GET …/accounts/{account_id}/notebooks/{short_id}/` |
| `accounts-partial-update` \* | no product: customer analytics |  | `PATCH …/accounts/{id}/` |
| `accounts-relationships-create` \* | no product: customer analytics |  | `POST …/accounts/{account_id}/relationships/` |
| `accounts-relationships-end-create` \* | no product: customer analytics |  | `POST …/accounts/{account_id}/relationships/{id}/end/` |
| `accounts-relationships-list` \* | no product: customer analytics |  | `GET …/accounts/{account_id}/relationships/` |
| `accounts-retrieve` \* | no product: customer analytics |  | `GET …/accounts/{id}/` |
| `accounts-summaries-list` \* | no product: customer analytics |  | `GET …/accounts/{id}/summaries/` |
| `announcements-channels-list` \* | no product: customer analytics |  | `GET …/announcements/channels/` |
| `announcements-create-execute` \* | no product: customer analytics |  | `POST …/announcements/` |
| `announcements-create-prepare` \* | no product: customer analytics |  | by its own code |
| `announcements-list` \* | no product: customer analytics |  | `GET …/announcements/` |
| `announcements-retrieve` \* | no product: customer analytics |  | `GET …/announcements/{short_id}/` |
| `custom-property-definitions-create` \* | no product: customer analytics |  | `POST …/custom_property_definitions/` |
| `custom-property-definitions-destroy` \* | no product: customer analytics |  | `DELETE …/custom_property_definitions/{id}/` |
| `custom-property-definitions-list` \* | no product: customer analytics |  | `GET …/custom_property_definitions/` |
| `custom-property-definitions-partial-update` \* | no product: customer analytics |  | `PATCH …/custom_property_definitions/{id}/` |
| `custom-property-definitions-retrieve` \* | no product: customer analytics |  | `GET …/custom_property_definitions/{id}/` |
| `custom-property-sources-backfill` \* | no product: customer analytics |  | `POST …/custom_property_sources/{id}/backfill/` |
| `custom-property-sources-create` \* | no product: customer analytics |  | `POST …/custom_property_sources/` |
| `custom-property-sources-destroy` \* | no product: customer analytics |  | `DELETE …/custom_property_sources/{id}/` |
| `custom-property-sources-list` \* | no product: customer analytics |  | `GET …/custom_property_sources/` |
| `custom-property-sources-partial-update` \* | no product: customer analytics |  | `PATCH …/custom_property_sources/{id}/` |
| `custom-property-sources-retrieve` \* | no product: customer analytics |  | `GET …/custom_property_sources/{id}/` |
| `custom-property-sources-runs-list` \* | no product: customer analytics |  | `GET …/custom_property_sources/{id}/runs/` |
| `custom-property-sources-sync` \* | no product: customer analytics |  | `POST …/custom_property_sources/{id}/sync/` |
| `customer-tasks-activities-list` \* | no product: customer analytics |  | `GET …/customer_tasks/{id}/activities/` |
| `customer-tasks-archive-create` \* | no product: customer analytics |  | `POST …/customer_tasks/{id}/archive/` |
| `customer-tasks-create` \* | no product: customer analytics |  | `POST …/customer_tasks/` |
| `customer-tasks-list` \* | no product: customer analytics |  | `GET …/customer_tasks/` |
| `customer-tasks-partial-update` \* | no product: customer analytics |  | `PATCH …/customer_tasks/{id}/` |
| `customer-tasks-restore-create` \* | no product: customer analytics |  | `POST …/customer_tasks/{id}/restore/` |
| `customer-tasks-retrieve` \* | no product: customer analytics |  | `GET …/customer_tasks/{id}/` |
| `event-streams-add-account` \* | no product: customer analytics |  | `POST …/event_streams/{id}/add_account/` |
| `event-streams-create` \* | no product: customer analytics |  | `POST …/event_streams/` |
| `event-streams-destroy` \* | no product: customer analytics |  | `DELETE …/event_streams/{id}/` |
| `event-streams-list` \* | no product: customer analytics |  | `GET …/event_streams/` |
| `event-streams-partial-update` \* | no product: customer analytics |  | `PATCH …/event_streams/{id}/` |
| `event-streams-remove-account` \* | no product: customer analytics |  | `POST …/event_streams/{id}/remove_account/` |
| `event-streams-send-test-message` \* | no product: customer analytics |  | `POST …/event_streams/{id}/send_test_message/` |
| `feature-request-product-areas-create` \* | no product: customer analytics |  | `POST …/feature_request_product_areas/` |
| `feature-request-product-areas-list` \* | no product: customer analytics |  | `GET …/feature_request_product_areas/` |
| `feature-request-product-areas-partial-update` \* | no product: customer analytics |  | `PATCH …/feature_request_product_areas/{id}/` |
| `feature-requests-add-account-create` \* | no product: customer analytics |  | `POST …/feature_requests/{id}/add_account/` |
| `feature-requests-add-evidence-create` \* | no product: customer analytics |  | `POST …/feature_requests/{id}/add_evidence/` |
| `feature-requests-archive-create` \* | no product: customer analytics |  | `POST …/feature_requests/{id}/archive/` |
| `feature-requests-create` \* | no product: customer analytics |  | `POST …/feature_requests/` |
| `feature-requests-history-list` \* | no product: customer analytics |  | `GET …/feature_requests/{id}/history/` |
| `feature-requests-link-github-create` \* | no product: customer analytics |  | `POST …/feature_requests/{id}/link_github/` |
| `feature-requests-list` \* | no product: customer analytics |  | `GET …/feature_requests/` |
| `feature-requests-partial-update` \* | no product: customer analytics |  | `PATCH …/feature_requests/{id}/` |
| `feature-requests-remove-evidence-create` \* | no product: customer analytics |  | `POST …/feature_requests/{id}/remove_evidence/` |
| `feature-requests-restore-create` \* | no product: customer analytics |  | `POST …/feature_requests/{id}/restore/` |
| `feature-requests-retrieve` \* | no product: customer analytics |  | `GET …/feature_requests/{id}/` |
| `feature-requests-status-history-list` \* | no product: customer analytics |  | `GET …/feature_requests/{id}/status_history/` |
| `feature-requests-update-evidence-create` \* | no product: customer analytics |  | `POST …/feature_requests/{id}/update_evidence/` |
| `usage-metrics-create` | no product: customer analytics |  | `POST …/groups_types/{group_type_index}/metrics/` |
| `usage-metrics-destroy` | no product: customer analytics |  | `DELETE …/groups_types/{group_type_index}/metrics/{id}/` |
| `usage-metrics-list` | no product: customer analytics |  | `GET …/groups_types/{group_type_index}/metrics/` |
| `usage-metrics-partial-update` | no product: customer analytics |  | `PATCH …/groups_types/{group_type_index}/metrics/{id}/` |
| `usage-metrics-retrieve` | no product: customer analytics |  | `GET …/groups_types/{group_type_index}/metrics/{id}/` |

## dashboards

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `dashboard-create` | works | yes | `POST …/dashboards/` |
| `dashboard-create-tile` | works | yes | `POST …/dashboards/{id}/create_text_tile/` |
| `dashboard-delete` | works | yes | `PATCH …/dashboards/{id}/` |
| `dashboard-delete-tile` | works | yes | `POST …/dashboards/{id}/delete_tile/` |
| `dashboard-get` | works | yes | `GET …/dashboards/{id}/` |
| `dashboard-insights-run` | fixed | yes | `GET …/dashboards/{id}/run_insights/` |
| `dashboard-reorder-tiles` | works | yes | `POST …/dashboards/{id}/reorder_tiles/` |
| `dashboard-templates-list` | works | yes | `GET …/dashboard_templates/` |
| `dashboard-templates-retrieve` | fixed | yes | `GET …/dashboard_templates/{id}/` |
| `dashboard-tile-copy` | works | yes | `POST …/dashboards/{id}/copy_tile/` |
| `dashboard-transfer-tile` | works | yes | `PATCH …/dashboards/{id}/move_tile/` |
| `dashboard-update` | works | yes | `PATCH …/dashboards/{id}/` |
| `dashboard-update-text-tile` | works | yes | `POST …/dashboards/{id}/update_text_tile/` |
| `dashboard-widget-catalog-list` | no product: widgets on dashboards |  | `GET …/dashboards/widget_catalog/` |
| `dashboard-widgets-batch-add` | no product: widgets on dashboards |  | `POST …/dashboards/{id}/widgets/batch/` |
| `dashboard-widgets-batch-update` | no product: widgets on dashboards |  | `PATCH …/dashboards/{id}/widgets/batch_update/` |
| `dashboard-widgets-run` | no product: widgets on dashboards |  | `GET …/dashboards/{id}/run_widgets/` |
| `dashboards-bulk-delete` | works | yes | `POST …/dashboards/bulk_delete/` |
| `dashboards-get-all` | works | yes | `GET …/dashboards/` |
| `dashboards-v2-boards-list` \* | no product: widgets on dashboards |  | `GET …/dashboard_v2/boards/` |

## data catalog

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `data-catalog-certification-certify-execute` | no product: the data catalog |  | `POST …/data_catalog/certifications/{id}/certify/` |
| `data-catalog-certification-certify-prepare` | no product: the data catalog |  | by its own code |
| `data-catalog-certification-deprecate-execute` | no product: the data catalog |  | `POST …/data_catalog/certifications/{id}/deprecate/` |
| `data-catalog-certification-deprecate-prepare` | no product: the data catalog |  | by its own code |
| `data-catalog-certification-propose` | no product: the data catalog |  | `POST …/data_catalog/certifications/` |
| `data-catalog-metric-approve-execute` | no product: the data catalog |  | `POST …/data_catalog/metrics/{name}/approve/` |
| `data-catalog-metric-approve-prepare` | no product: the data catalog |  | by its own code |
| `data-catalog-metric-create` | no product: the data catalog |  | `POST …/data_catalog/metrics/` |
| `data-catalog-metric-delete-execute` | no product: the data catalog |  | `DELETE …/data_catalog/metrics/{name}/` |
| `data-catalog-metric-delete-prepare` | no product: the data catalog |  | by its own code |
| `data-catalog-metric-run` | no product: the data catalog |  | `POST …/data_catalog/metrics/{name}/run/` |
| `data-catalog-metric-update` | no product: the data catalog |  | `PATCH …/data_catalog/metrics/{name}/` |
| `data-catalog-metrics-refresh-from-insight-create` | no product: the data catalog |  | `POST …/data_catalog/metrics/{name}/refresh_from_insight/` |
| `data-catalog-relationship-accept-execute` | no product: the data catalog |  | `POST …/data_catalog/relationship_proposals/{id}/accept/` |
| `data-catalog-relationship-accept-prepare` | no product: the data catalog |  | by its own code |
| `data-catalog-relationship-propose` | no product: the data catalog |  | `POST …/data_catalog/relationship_proposals/` |
| `data-catalog-relationship-reject-execute` | no product: the data catalog |  | `POST …/data_catalog/relationship_proposals/{id}/reject/` |
| `data-catalog-relationship-reject-prepare` | no product: the data catalog |  | by its own code |
| `metric-describe` | no product: metrics |  | `GET …/data_catalog/metrics/{name}/` |
| `metric-list` | no product: metrics |  | `GET …/data_catalog/metrics/` |

## data quality

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `data-quality-check-create` | no product: checks of data quality |  | `POST …/data_quality_checks/` |
| `data-quality-check-delete` | no product: checks of data quality |  | `DELETE …/data_quality_checks/{id}/` |
| `data-quality-check-results` | no product: checks of data quality |  | `GET …/data_quality_checks/{id}/runs/` |
| `data-quality-check-run` | no product: checks of data quality |  | `POST …/data_quality_checks/{id}/run/` |
| `data-quality-check-schedule` | no product: checks of data quality |  | `PATCH …/data_quality_checks/schedule/` |
| `data-quality-check-types` | no product: checks of data quality |  | `GET …/data_quality_checks/check_types/` |
| `data-quality-check-update` | no product: checks of data quality |  | `PATCH …/data_quality_checks/{id}/` |
| `data-quality-run` | no product: checks of data quality |  | `POST …/data_quality_runs/` |
| `data-quality-subjects` | no product: checks of data quality |  | `GET …/data_quality_checks/subjects/` |

## data schema

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `read-data-schema` | fixed | yes | `POST …/mcp_tools/read_taxonomy/` |

## data warehouse

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `data-warehouse-data-health-issues-retrieve` | no product: the data warehouse and its sources |  | `GET …/data_warehouse/data_health_issues/` |
| `external-data-sources-db-schema` | no product: the data warehouse and its sources |  | by its own code |
| `external-data-sources-jobs` | no product: the data warehouse and its sources |  | by its own code |
| `external-data-sources-preview-resource` | no product: the data warehouse and its sources |  | by its own code |
| `external-data-sync-logs` | no product: the data warehouse and its sources |  | by its own code |
| `managed-warehouse-metric-history-get` \* | no product: the managed data warehouse |  | `GET …/data_warehouse/managed-warehouse-monitoring-timeseries/` |
| `managed-warehouse-monitoring-get` \* | no product: the managed data warehouse |  | `GET …/data_warehouse/managed-warehouse-monitoring/` |
| `managed-warehouse-trino-metric-history-get` \* | no product: the managed data warehouse |  | `GET …/data_warehouse/managed-warehouse-trino-monitoring-timeseries/` |
| `managed-warehouse-trino-monitoring-get` \* | no product: the managed data warehouse |  | `GET …/data_warehouse/managed-warehouse-trino-monitoring/` |
| `saved-query-column-annotations-create` | no product: the data warehouse and its sources |  | `POST …/saved_query_column_annotations/` |
| `saved-query-column-annotations-list` | no product: the data warehouse and its sources |  | `GET …/saved_query_column_annotations/` |
| `sql-variables-create` | works | yes | `POST …/insight_variables/` |
| `sql-variables-delete` | works | yes | `DELETE …/insight_variables/{id}/` |
| `sql-variables-update` | works | yes | `PATCH …/insight_variables/{id}/` |
| `view-check-incremental` | no product: the data warehouse and its sources |  | `POST …/warehouse_saved_queries/check_incremental/` |
| `view-create` | no product: the data warehouse and its sources |  | `POST …/warehouse_saved_queries/` |
| `view-delete` | no product: the data warehouse and its sources |  | `DELETE …/warehouse_saved_queries/{id}/` |
| `view-get` | no product: the data warehouse and its sources |  | `GET …/warehouse_saved_queries/{id}/` |
| `view-list` | no product: the data warehouse and its sources |  | `GET …/warehouse_saved_queries/` |
| `view-materialize` | no product: the data warehouse and its sources |  | `POST …/warehouse_saved_queries/{id}/materialize/` |
| `view-rename` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_saved_queries/{id}/rename/` |
| `view-rename-plan` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_saved_queries/{id}/rename_plan/` |
| `view-resume` | no product: the data warehouse and its sources |  | `POST …/warehouse_saved_queries/{id}/resume/` |
| `view-run` | no product: the data warehouse and its sources |  | `POST …/warehouse_saved_queries/{id}/run/` |
| `view-run-history` | no product: the data warehouse and its sources |  | `GET …/warehouse_saved_queries/{id}/run_history/` |
| `view-unmaterialize` | no product: the data warehouse and its sources |  | `POST …/warehouse_saved_queries/{id}/revert_materialization/` |
| `view-update` | no product: the data warehouse and its sources |  | `PATCH …/warehouse_saved_queries/{id}/` |
| `warehouse-column-annotations-create` | no product: the data warehouse and its sources |  | `POST …/warehouse_column_annotations/` |
| `warehouse-column-annotations-list` | no product: the data warehouse and its sources |  | `GET …/warehouse_column_annotations/` |
| `warehouse-column-annotations-partial-update` | no product: the data warehouse and its sources |  | `PATCH …/warehouse_column_annotations/{id}/` |
| `warehouse-tables-refresh-schema-create` | no product: the data warehouse and its sources |  | `POST …/warehouse_tables/{id}/refresh_schema/` |

## debug

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `debug-mcp-ui-apps` | no product: feedback to PostHog |  | by its own code |

## docs

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `docs-search` | no product: a search in PostHog's documentation |  | `POST …/mcp_tools/docs_search/` |

## early access features

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `early-access-feature-create` | works | yes | `POST …/early_access_feature/` |
| `early-access-feature-destroy` | works | yes | `DELETE …/early_access_feature/{id}/` |
| `early-access-feature-list` | works | yes | `GET …/early_access_feature/` |
| `early-access-feature-partial-update` | works | yes | `PATCH …/early_access_feature/{id}/` |
| `early-access-feature-retrieve` | works | yes | `GET …/early_access_feature/{id}/` |

## endpoints

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `endpoint-create` | no product: API endpoints made from queries |  | `POST …/endpoints/` |
| `endpoint-delete` | no product: API endpoints made from queries |  | `PATCH …/endpoints/{name}/` |
| `endpoint-get` | no product: API endpoints made from queries |  | `GET …/endpoints/{name}/` |
| `endpoint-logs` | no product: API endpoints made from queries |  | `GET …/endpoints/{name}/logs/` |
| `endpoint-materialization-status` | no product: API endpoints made from queries |  | `GET …/endpoints/{name}/materialization_status/` |
| `endpoint-openapi-spec` | no product: API endpoints made from queries |  | `GET …/endpoints/{name}/openapi.json/` |
| `endpoint-run` | no product: API endpoints made from queries |  | `POST …/endpoints/{name}/run/` |
| `endpoint-update` | no product: API endpoints made from queries |  | `PATCH …/endpoints/{name}/` |
| `endpoint-versions` | no product: API endpoints made from queries |  | `GET …/endpoints/{name}/versions/` |
| `endpoints-get-all` | no product: API endpoints made from queries |  | `GET …/endpoints/` |
| `endpoints-last-execution-times` | no product: API endpoints made from queries |  | `POST …/endpoints/last_execution_times/` |
| `endpoints-materialization-preview` | no product: API endpoints made from queries |  | `POST …/endpoints/{name}/materialization_preview/` |

## engineering analytics

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `engineering-analytics-broken-tests` \* | no product: engineering analytics |  | `GET …/engineering_analytics/broken_tests/` |
| `engineering-analytics-ci-failure-logs` \* | no product: engineering analytics |  | `GET …/engineering_analytics/ci_failure_logs/` |
| `engineering-analytics-flaky-tests` \* | no product: engineering analytics |  | `GET …/engineering_analytics/flaky_tests/` |
| `engineering-analytics-pr-cost` \* | no product: engineering analytics |  | `GET …/engineering_analytics/pr_cost/` |
| `engineering-analytics-run-failure-logs` \* | no product: engineering analytics |  | `GET …/engineering_analytics/run_failure_logs/` |
| `engineering-analytics-sources` \* | no product: engineering analytics |  | `GET …/engineering_analytics/sources/` |
| `engineering-analytics-team-ci-health` \* | no product: engineering analytics |  | `GET …/engineering_analytics/team_ci_health/` |
| `engineering-analytics-workflow-jobs` \* | no product: engineering analytics |  | `GET …/engineering_analytics/workflow_jobs/` |
| `engineering-analytics-workflow-runner-costs` \* | no product: engineering analytics |  | `GET …/engineering_analytics/workflow_runner_costs/` |
| `pr-lifecycle` \* | no product: engineering analytics |  | `GET …/engineering_analytics/pr_lifecycle/` |
| `pull-requests` \* | no product: engineering analytics |  | `GET …/engineering_analytics/pull_requests/` |
| `workflow-health` \* | no product: engineering analytics |  | `GET …/engineering_analytics/workflow_health/` |

## error tracking

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `error-tracking-alerts-create` | fixed |  | `POST …/hog_functions/` |
| `error-tracking-alerts-delete` | fixed |  | `PATCH …/hog_functions/{id}/` |
| `error-tracking-alerts-list` | fixed |  | `GET …/hog_functions/` |
| `error-tracking-alerts-partial-update` | fixed |  | `PATCH …/hog_functions/{id}/` |
| `error-tracking-assignment-rules-create` | fixed | yes | `POST …/error_tracking/assignment_rules/` |
| `error-tracking-assignment-rules-list` | fixed | yes | `GET …/error_tracking/assignment_rules/` |
| `error-tracking-bypass-rules-create` | not here: Errors have no rate limit here that a rule could pass by |  | `POST …/error_tracking/bypass_rules/` |
| `error-tracking-bypass-rules-list` | not here: Errors have no rate limit here that a rule could pass by |  | `GET …/error_tracking/bypass_rules/` |
| `error-tracking-bypass-rules-update` | not here: Errors have no rate limit here that a rule could pass by |  | `PUT …/error_tracking/bypass_rules/{id}/` |
| `error-tracking-external-references-create` | not here: We have no connection to trackers; an issue takes links to tickets instead |  | `POST …/error_tracking/external_references/` |
| `error-tracking-external-references-link` | not here: We have no connection to trackers; an issue takes links to tickets instead |  | `POST …/error_tracking/external_references/link_issue/` |
| `error-tracking-grouping-rules-create` | fixed | yes | `POST …/error_tracking/grouping_rules/` |
| `error-tracking-grouping-rules-list` | fixed | yes | `GET …/error_tracking/grouping_rules/` |
| `error-tracking-grouping-rules-update` | fixed | yes | `PUT …/error_tracking/grouping_rules/{id}/` |
| `error-tracking-issues-assign-partial-update` | works | yes | `PATCH …/error_tracking/issues/{id}/assign/` |
| `error-tracking-issues-merge-create` | works | yes | `POST …/error_tracking/issues/{id}/merge/` |
| `error-tracking-issues-partial-update` | works | yes | `PATCH …/error_tracking/issues/{id}/` |
| `error-tracking-issues-split-create` | works | yes | `POST …/error_tracking/issues/{id}/split/` |
| `error-tracking-issues-tag-definitions-retrieve` \* | fixed | yes | `GET …/error_tracking/issues/tag_definitions/` |
| `error-tracking-issues-tag-partial-update` \* | fixed | yes | `PATCH …/error_tracking/issues/{id}/tag/` |
| `error-tracking-platform-alerts-create` \* | no product: alerts of the platform |  | `POST …/platform_alerts/` |
| `error-tracking-platform-alerts-delete` \* | no product: alerts of the platform |  | `DELETE …/platform_alerts/{id}/` |
| `error-tracking-platform-alerts-destinations-create` \* | no product: alerts of the platform |  | `POST …/platform_alerts/{id}/destinations/` |
| `error-tracking-platform-alerts-destinations-delete` \* | no product: alerts of the platform |  | `POST …/platform_alerts/{id}/destinations/delete/` |
| `error-tracking-platform-alerts-destinations-list` \* | no product: alerts of the platform |  | `GET …/platform_alerts/{id}/destinations/` |
| `error-tracking-platform-alerts-list` \* | no product: alerts of the platform |  | `GET …/platform_alerts/` |
| `error-tracking-platform-alerts-partial-update` \* | no product: alerts of the platform |  | `PATCH …/platform_alerts/{id}/` |
| `error-tracking-platform-alerts-retrieve` \* | no product: alerts of the platform |  | `GET …/platform_alerts/{id}/` |
| `error-tracking-recommendations-list` | not here: It is advice on setting up PostHog itself |  | `GET …/error_tracking/recommendations/` |
| `error-tracking-releases-list` | works | yes | `GET …/error_tracking/releases/` |
| `error-tracking-releases-retrieve` | fixed | yes | `GET …/error_tracking/releases/{id}/` |
| `error-tracking-settings-get` | fixed | yes | `GET …/error_tracking/settings/retrieve_settings/` |
| `error-tracking-settings-update` | fixed | yes | `PATCH …/error_tracking/settings/update_settings/` |
| `error-tracking-severity-rules-create` | fixed | yes | `POST …/error_tracking/severity_rules/` |
| `error-tracking-severity-rules-list` | fixed | yes | `GET …/error_tracking/severity_rules/` |
| `error-tracking-severity-rules-update` | fixed | yes | `PUT …/error_tracking/severity_rules/{id}/` |
| `error-tracking-suppression-rules-create` | fixed | yes | `POST …/error_tracking/suppression_rules/` |
| `error-tracking-suppression-rules-list` | fixed | yes | `GET …/error_tracking/suppression_rules/` |
| `error-tracking-suppression-rules-update` | fixed | yes | `PUT …/error_tracking/suppression_rules/{id}/` |
| `error-tracking-symbol-sets-download-retrieve` | works | yes | `GET …/error_tracking/symbol_sets/{id}/download/` |
| `error-tracking-symbol-sets-list` | works | yes | `GET …/error_tracking/symbol_sets/` |
| `error-tracking-symbol-sets-retrieve` | works | yes | `GET …/error_tracking/symbol_sets/{id}/` |
| `error-tracking-tag-rules-create` \* | fixed | yes | `POST …/error_tracking/tag_rules/` |
| `error-tracking-tag-rules-delete` \* | fixed | yes | `DELETE …/error_tracking/tag_rules/{id}/` |
| `error-tracking-tag-rules-list` \* | fixed | yes | `GET …/error_tracking/tag_rules/` |
| `error-tracking-tag-rules-update` \* | fixed | yes | `PATCH …/error_tracking/tag_rules/{id}/` |
| `query-error-tracking-issue` | fixed | yes | `POST …/error_tracking/query/issue/` |
| `query-error-tracking-issue-events` | fixed | yes | `POST …/error_tracking/query/issue_events/` |
| `query-error-tracking-issues-list` | fixed | yes | `POST …/error_tracking/query/issues/` |

## events

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `event-definition-create` | works | yes | `POST …/event_definitions/` |
| `event-definition-get` | works | yes | by its own code |
| `event-definition-update` | works | yes | `PATCH …/event_definitions/{id}/` |
| `property-definition-update` | works | yes | by its own code |

## experiments

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `experiment-activity` | works | yes | `GET …/experiments/{id}/activity/` |
| `experiment-archive` | works | yes | `POST …/experiments/{id}/archive/` |
| `experiment-calculate-running-time` | works | yes | `POST …/experiments/calculate_running_time/` |
| `experiment-cleanup-task` | not here: It is a task for a coding agent |  | `GET …/experiments/{id}/flag_cleanup_task/` |
| `experiment-copy-to-project` | works | yes | `POST …/experiments/{id}/copy_to_project/` |
| `experiment-create` | works | yes | `POST …/experiments/` |
| `experiment-create-from-prompt` | fixed | yes | `POST …/experiments/create_from_prompt/` |
| `experiment-delete` | works | yes | `PATCH …/experiments/{id}/` |
| `experiment-duplicate` | works | yes | `POST …/experiments/{id}/duplicate/` |
| `experiment-end` | works | yes | `POST …/experiments/{id}/end/` |
| `experiment-freeze-exposure` | works | yes | `POST …/experiments/{id}/freeze_exposure/` |
| `experiment-get` | works | yes | `GET …/experiments/{id}/` |
| `experiment-get-by-flag-key` | works | yes | by its own code |
| `experiment-health-get` | works | yes | `GET …/experiments/{id}/`, `GET …/experiments/{id}/health/`, `POST …/query/` |
| `experiment-holdouts-create` | works | yes | `POST …/experiment_holdouts/` |
| `experiment-holdouts-destroy` | works | yes | `DELETE …/experiment_holdouts/{id}/` |
| `experiment-holdouts-list` | works | yes | `GET …/experiment_holdouts/` |
| `experiment-holdouts-partial-update` | works | yes | `PATCH …/experiment_holdouts/{id}/` |
| `experiment-holdouts-retrieve` | works | yes | `GET …/experiment_holdouts/{id}/` |
| `experiment-launch` | works | yes | `POST …/experiments/{id}/launch/` |
| `experiment-list` | works | yes | `GET …/experiments/` |
| `experiment-metrics-recalculation-create` | fixed | yes | `POST …/experiments/{id}/metrics_recalculation/` |
| `experiment-metrics-recalculation-latest-retrieve` | fixed | yes | `GET …/experiments/{id}/metrics_recalculation/latest/` |
| `experiment-metrics-recalculation-retrieve` | fixed |  | `GET …/experiments/{id}/metrics_recalculation/{recalculation_id}/` |
| `experiment-migrate` | not here: Metrics of the old kind are kept but not calculated, and nothing turns them into new ones |  | `POST …/experiments/{id}/migrate/` |
| `experiment-pause` | works | yes | `POST …/experiments/{id}/pause/` |
| `experiment-prompt-templates` | fixed | yes | `GET …/experiments/prompt_templates/` |
| `experiment-reset` | works | yes | `POST …/experiments/{id}/reset/` |
| `experiment-results-get` | works | yes | `GET …/experiments/{id}/`, `GET …/experiments/{id}/health/`, `POST …/query/` |
| `experiment-resume` | works | yes | `POST …/experiments/{id}/resume/` |
| `experiment-saved-metrics-create` | works | yes | `POST …/experiment_saved_metrics/` |
| `experiment-saved-metrics-destroy` | works | yes | `DELETE …/experiment_saved_metrics/{id}/` |
| `experiment-saved-metrics-list` | works | yes | `GET …/experiment_saved_metrics/` |
| `experiment-saved-metrics-partial-update` | works | yes | `PATCH …/experiment_saved_metrics/{id}/` |
| `experiment-saved-metrics-retrieve` | works | yes | `GET …/experiment_saved_metrics/{id}/` |
| `experiment-setup-context` \* | fixed | yes | `POST …/experiments/setup_context/` |
| `experiment-ship-variant` | works | yes | `POST …/experiments/{id}/ship_variant/` |
| `experiment-stats` | works | yes | `GET …/experiments/stats/` |
| `experiment-timeseries-results` | works | yes | `GET …/experiments/{id}/timeseries_results/` |
| `experiment-unarchive` | works | yes | `POST …/experiments/{id}/unarchive/` |
| `experiment-unfreeze-exposure` | works | yes | `POST …/experiments/{id}/unfreeze_exposure/` |
| `experiment-update` | works | yes | `PATCH …/experiments/{id}/` |
| `experiments-bulk-update-tags-create` | works | yes | `POST …/experiments/bulk_update_tags/` |
| `experiments-session-event-deltas-create` \* | works | yes | `POST …/experiments/{id}/session_event_deltas/` |

## feedback

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `agent-feedback` | no product: feedback to PostHog |  | by its own code |

## field notes

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `field-notes-get` \* | no product: field notes |  | `GET …/field_notes/{id}/` |
| `field-notes-list` \* | no product: field notes |  | `GET …/field_notes/` |
| `field-notes-partial-update` \* | no product: field notes |  | `PATCH …/field_notes/{id}/` |

## flags

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `create-feature-flag` | works | yes | `POST …/feature_flags/` |
| `delete-feature-flag` | works | yes | `PATCH …/feature_flags/{id}/` |
| `feature-flag-archive` | fixed | yes | `POST …/feature_flags/{id}/archive/` |
| `feature-flag-delete-in-projects` \* | fixed | yes | `POST …/feature_flags/delete_in_projects/` |
| `feature-flag-disable` | fixed | yes | `POST …/feature_flags/{id}/disable/` |
| `feature-flag-enable` | fixed | yes | `POST …/feature_flags/{id}/enable/` |
| `feature-flag-get-all` | works | yes | `GET …/feature_flags/` |
| `feature-flag-get-definition` | works | yes | `GET …/feature_flags/{id}/` |
| `feature-flag-get-definition-by-key` | works | yes | by its own code |
| `feature-flag-get-version` | fixed | yes | `GET …/feature_flags/{id}/versions/{version_number}/` |
| `feature-flag-restore` | works | yes | `PATCH …/feature_flags/{id}/` |
| `feature-flag-restore-version` \* | fixed | yes | `POST …/feature_flags/{id}/versions/{version_number}/restore/` |
| `feature-flag-roll-out-to-everyone` | fixed | yes | `POST …/feature_flags/{id}/roll_out_to_everyone/` |
| `feature-flag-rules-update` \* | not here: A flag has conditions here, and no rules |  | `PATCH …/feature_flags/{id}/` |
| `feature-flag-set-release-condition-rollout` | fixed | yes | `POST …/feature_flags/{id}/set_release_condition_rollout/` |
| `feature-flag-unarchive` | fixed | yes | `POST …/feature_flags/{id}/unarchive/` |
| `feature-flags-activity-retrieve` | works | yes | `GET …/feature_flags/{id}/activity/` |
| `feature-flags-bulk-delete-create` | works | yes | `POST …/feature_flags/bulk_delete/` |
| `feature-flags-bulk-keys-retrieve` | fixed | yes | `POST …/feature_flags/bulk_keys/` |
| `feature-flags-bulk-update-tags-create` | works | yes | `POST …/feature_flags/bulk_update_tags/` |
| `feature-flags-copy-dependencies-check` | fixed | yes | `POST …/feature_flags/copy_flags/dependency_requirements/` |
| `feature-flags-copy-flags-create` | fixed | yes | `POST …/feature_flags/copy_flags/` |
| `feature-flags-dependent-flags-retrieve` | works | yes | `GET …/feature_flags/{id}/dependent_flags/` |
| `feature-flags-evaluation-reasons-retrieve` | works | yes | `GET …/feature_flags/evaluation_reasons/` |
| `feature-flags-my-flags-retrieve` | fixed |  | `GET …/feature_flags/my_flags/` |
| `feature-flags-status-retrieve` | fixed | yes | `GET …/feature_flags/{id}/status/` |
| `feature-flags-test-evaluation-create` | works | yes | `POST …/feature_flags/{id}/test_evaluation/` |
| `feature-flags-user-blast-radius-create` | works | yes | `POST …/feature_flags/user_blast_radius/` |
| `scheduled-changes-create` | works | yes | `POST …/scheduled_changes/` |
| `scheduled-changes-delete` | works | yes | `DELETE …/scheduled_changes/{id}/` |
| `scheduled-changes-get` | works | yes | `GET …/scheduled_changes/{id}/` |
| `scheduled-changes-list` | works | yes | `GET …/scheduled_changes/` |
| `scheduled-changes-update` | works | yes | `PATCH …/scheduled_changes/{id}/` |
| `update-feature-flag` | works | yes | `PATCH …/feature_flags/{id}/` |

## groups

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `groups-create` | works | yes | `POST …/groups/` |
| `groups-delete-property` | works | yes | `POST …/groups/delete_property/` |
| `groups-find` | works | yes | `GET …/groups/find/` |
| `groups-list` | works | yes | `GET …/groups/` |
| `groups-types-list` | works | yes | `GET …/groups_types/` |
| `groups-update-property` | works | yes | `POST …/groups/update_property/` |

## health issues

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `health-issues-get` | no product: checks of the health of a project |  | `GET …/health_issues/{id}/` |
| `health-issues-list` | no product: checks of the health of a project |  | `GET …/health_issues/` |
| `health-issues-summary` | no product: checks of the health of a project |  | `GET …/health_issues/summary/` |

## hog function templates

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `cdp-function-templates-list` | fixed | yes | `GET …/hog_function_templates/` |
| `cdp-function-templates-retrieve` | fixed | yes | `GET …/hog_function_templates/{template_id}/` |

## hog functions

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `cdp-functions-create` | fixed | yes | `POST …/hog_functions/` |
| `cdp-functions-delete` | fixed | yes | `PATCH …/hog_functions/{id}/` |
| `cdp-functions-discard-draft` | not here: Destinations have no code of their own, so no versions, drafts or order |  | `POST …/hog_functions/{id}/discard_draft/` |
| `cdp-functions-get-revision` | not here: Destinations have no code of their own, so no versions, drafts or order |  | `GET …/hog_functions/{id}/revisions/{version}/` |
| `cdp-functions-invocations-create` | fixed | yes | `POST …/hog_functions/{id}/invocations/` |
| `cdp-functions-list` | fixed | yes | `GET …/hog_functions/` |
| `cdp-functions-list-revisions` | not here: Destinations have no code of their own, so no versions, drafts or order |  | `GET …/hog_functions/{id}/revisions/` |
| `cdp-functions-logs-retrieve` | fixed | yes | `GET …/hog_functions/{id}/logs/` |
| `cdp-functions-metrics-retrieve` | fixed | yes | `GET …/hog_functions/{id}/metrics/` |
| `cdp-functions-partial-update` | fixed | yes | `PATCH …/hog_functions/{id}/` |
| `cdp-functions-publish` | not here: Destinations have no code of their own, so no versions, drafts or order |  | `POST …/hog_functions/{id}/publish/` |
| `cdp-functions-rearrange-partial-update` | not here: Destinations have no code of their own, so no versions, drafts or order |  | `PATCH …/hog_functions/rearrange/` |
| `cdp-functions-restore-revision` | not here: Destinations have no code of their own, so no versions, drafts or order |  | `POST …/hog_functions/{id}/revisions/{version}/restore/` |
| `cdp-functions-retrieve` | fixed | yes | `GET …/hog_functions/{id}/` |

## insights

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `explain-chart` \* | works |  | `GET …/insights/{id}/`, `POST …/query/` |
| `explain-chart-save` \* | not here: Explanations of charts are not stored |  | `GET …/insights/{id}/`, `POST …/query/`, `POST …/insights/{insight_id}/explanations/`, `PUT …/insights/{insight_id}/explanations/{id}/` |
| `insight-query` | works | yes | `POST …/query/` |
| `query-funnel` | works | yes | `POST …/query/` |
| `query-funnel-actors` | works | yes | `POST …/query/` |
| `query-lifecycle` | works | yes | `POST …/query/` |
| `query-lifecycle-actors` | works | yes | `POST …/query/` |
| `query-paths` | works | yes | `POST …/query/` |
| `query-paths-actors` | works | yes | `POST …/query/` |
| `query-retention` | works | yes | `POST …/query/` |
| `query-retention-actors` | works | yes | `POST …/query/` |
| `query-stickiness` | works | yes | `POST …/query/` |
| `query-stickiness-actors` | works | yes | `POST …/query/` |
| `query-trends` | works | yes | `POST …/query/` |
| `query-trends-actors` | works | yes | `POST …/query/` |

## integrations

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `integration-delete` | no product: integrations with other services |  | `DELETE …/integrations/{id}/` |
| `integration-get` | no product: integrations with other services |  | `GET …/integrations/{id}/` |
| `integrations-channels-retrieve` | no product: integrations with other services |  | `GET …/integrations/{id}/channels/` |
| `integrations-domain-connect-apply-url-create` | no product: integrations with other services |  | `POST …/integrations/domain-connect/apply-url/` |
| `integrations-domain-connect-check-retrieve` | no product: integrations with other services |  | `GET …/integrations/domain-connect/check/` |
| `integrations-email-create` | no product: integrations with other services |  | `POST …/integrations/` |
| `integrations-email-partial-update` | no product: integrations with other services |  | `PATCH …/integrations/{id}/email/` |
| `integrations-email-status-retrieve` | no product: integrations with other services |  | `GET …/integrations/{id}/email/status/` |
| `integrations-email-verify-create` | no product: integrations with other services |  | `POST …/integrations/{id}/email/verify/` |
| `integrations-github-repos-retrieve` | no product: integrations with other services |  | `GET …/integrations/{id}/github_repos/` |
| `integrations-jira-projects-retrieve` | no product: integrations with other services |  | `GET …/integrations/{id}/jira_projects/` |
| `integrations-linear-teams-retrieve` | no product: integrations with other services |  | `GET …/integrations/{id}/linear_teams/` |
| `integrations-list` | no product: integrations with other services |  | `GET …/integrations/` |
| `integrations-push-tokens-create` | no product: integrations with other services |  | `POST …/integrations/{id}/push_tokens/` |
| `integrations-users-retrieve` | no product: integrations with other services |  | `GET …/integrations/{id}/users/` |
| `posthog-connection-call` \* | no product: integrations with other services |  | by its own code |
| `posthog-connection-forward` \* | no product: integrations with other services |  | `POST …/posthog_connections/{id}/forward/` |

## links

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `generate-app-url` | works |  | by its own code |

## llm analytics

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `get-llm-total-costs-for-project` | works | yes | `POST …/query/` |
| `llma-clustering-config-get` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/clustering_config/` |
| `llma-clustering-config-set-enabled` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `POST …/llm_analytics/clustering_config/set_enabled/` |
| `llma-clustering-config-set-event-filters` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `POST …/llm_analytics/clustering_config/set_event_filters/` |
| `llma-clustering-job-create` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `POST …/llm_analytics/clustering_jobs/` |
| `llma-clustering-job-delete` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `DELETE …/llm_analytics/clustering_jobs/{id}/` |
| `llma-clustering-job-get` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/clustering_jobs/{id}/` |
| `llma-clustering-job-list` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/clustering_jobs/` |
| `llma-clustering-job-update` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `PATCH …/llm_analytics/clustering_jobs/{id}/` |
| `llma-dataset-archive` \* | no product: datasets of AI calls |  | `POST …/datasets/{id}/archive/` |
| `llma-dataset-create` \* | no product: datasets of AI calls |  | `POST …/datasets/` |
| `llma-dataset-get` \* | no product: datasets of AI calls |  | `GET …/datasets/{id}/` |
| `llma-dataset-item-archive` \* | no product: datasets of AI calls |  | `POST …/dataset_items/{dataset_item_id}/archive/` |
| `llma-dataset-item-create` \* | no product: datasets of AI calls |  | `POST …/dataset_items/` |
| `llma-dataset-item-get` \* | no product: datasets of AI calls |  | `GET …/dataset_items/{dataset_item_id}/` |
| `llma-dataset-item-list` \* | no product: datasets of AI calls |  | `GET …/dataset_items/` |
| `llma-dataset-item-restore` \* | no product: datasets of AI calls |  | `POST …/dataset_items/{dataset_item_id}/restore/` |
| `llma-dataset-item-update` \* | no product: datasets of AI calls |  | `PATCH …/dataset_items/{dataset_item_id}/` |
| `llma-dataset-item-version-list` \* | no product: datasets of AI calls |  | `GET …/dataset_items/{dataset_item_id}/versions/` |
| `llma-dataset-list` \* | no product: datasets of AI calls |  | `GET …/datasets/` |
| `llma-dataset-restore` \* | no product: datasets of AI calls |  | `POST …/datasets/{id}/restore/` |
| `llma-dataset-revision-list` \* | no product: datasets of AI calls |  | `GET …/datasets/{id}/revisions/` |
| `llma-dataset-update` \* | no product: datasets of AI calls |  | `PATCH …/datasets/{id}/` |
| `llma-evaluation-backfill-cancel` | no product: evaluations of AI calls |  | `POST …/evaluations/{evaluation_id}/backfills/{id}/cancel/` |
| `llma-evaluation-backfill-create` | no product: evaluations of AI calls |  | `POST …/evaluations/{evaluation_id}/backfills/` |
| `llma-evaluation-backfill-estimate` | no product: evaluations of AI calls |  | `POST …/evaluations/{evaluation_id}/backfills/estimate/` |
| `llma-evaluation-backfill-get` | no product: evaluations of AI calls |  | `GET …/evaluations/{evaluation_id}/backfills/{id}/` |
| `llma-evaluation-backfill-list` | no product: evaluations of AI calls |  | `GET …/evaluations/{evaluation_id}/backfills/` |
| `llma-evaluation-config-get` | no product: evaluations of AI calls |  | `GET …/llm_analytics/evaluation_config/` |
| `llma-evaluation-config-set-active-key` | no product: evaluations of AI calls |  | `POST …/llm_analytics/evaluation_config/set_active_key/` |
| `llma-evaluation-create` | no product: evaluations of AI calls |  | `POST …/evaluations/` |
| `llma-evaluation-delete` | no product: evaluations of AI calls |  | `PATCH …/evaluations/{id}/` |
| `llma-evaluation-directory-create` | no product: evaluations of AI calls |  | `POST …/evaluation_directories/` |
| `llma-evaluation-directory-delete` | no product: evaluations of AI calls |  | `DELETE …/evaluation_directories/{id}/` |
| `llma-evaluation-directory-get` | no product: evaluations of AI calls |  | `GET …/evaluation_directories/{id}/` |
| `llma-evaluation-directory-list` | no product: evaluations of AI calls |  | `GET …/evaluation_directories/` |
| `llma-evaluation-directory-update` | no product: evaluations of AI calls |  | `PATCH …/evaluation_directories/{id}/` |
| `llma-evaluation-get` | no product: evaluations of AI calls |  | `GET …/evaluations/{id}/` |
| `llma-evaluation-judge-models` | no product: evaluations of AI calls |  | `GET …/llm_analytics/models/` |
| `llma-evaluation-list` | no product: evaluations of AI calls |  | `GET …/evaluations/` |
| `llma-evaluation-report-create` | no product: evaluations of AI calls |  | `POST …/llm_analytics/evaluation_reports/` |
| `llma-evaluation-report-generate` | no product: evaluations of AI calls |  | `POST …/llm_analytics/evaluation_reports/{id}/generate/` |
| `llma-evaluation-report-get` | no product: evaluations of AI calls |  | `GET …/llm_analytics/evaluation_reports/{id}/` |
| `llma-evaluation-report-list` | no product: evaluations of AI calls |  | `GET …/llm_analytics/evaluation_reports/` |
| `llma-evaluation-report-run-list` | no product: evaluations of AI calls |  | `GET …/llm_analytics/evaluation_reports/{id}/runs/` |
| `llma-evaluation-report-update` | no product: evaluations of AI calls |  | `PATCH …/llm_analytics/evaluation_reports/{id}/` |
| `llma-evaluation-run` | no product: evaluations of AI calls |  | `POST …/evaluation_runs/` |
| `llma-evaluation-test-hog` | no product: evaluations of AI calls |  | `POST …/evaluations/test_hog/` |
| `llma-evaluation-update` | no product: evaluations of AI calls |  | `PATCH …/evaluations/{id}/` |
| `llma-offline-experiment-complete` | no product: evaluations of AI calls |  | `POST …/ai_observability/offline_experiments/{id}/complete/` |
| `llma-offline-experiment-create` | no product: evaluations of AI calls |  | `POST …/ai_observability/offline_experiments/` |
| `llma-offline-experiment-fail` | no product: evaluations of AI calls |  | `POST …/ai_observability/offline_experiments/{id}/fail/` |
| `llma-offline-experiment-get` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_experiments/{id}/` |
| `llma-offline-experiment-item-get` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_experiments/{id}/items/{item_id}/` |
| `llma-offline-experiment-item-list` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_experiments/{id}/items/` |
| `llma-offline-experiment-item-payload-get` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_experiments/{id}/items/{item_id}/payload/` |
| `llma-offline-experiment-item-payload-update` | no product: evaluations of AI calls |  | `PATCH …/ai_observability/offline_experiments/{id}/items/{item_id}/payload/` |
| `llma-offline-experiment-item-result-list` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_experiments/{id}/items/{item_id}/results/` |
| `llma-offline-experiment-item-update` | no product: evaluations of AI calls |  | `PATCH …/ai_observability/offline_experiments/{id}/items/{item_id}/` |
| `llma-offline-experiment-list` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_experiments/` |
| `llma-offline-experiment-result-cells` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_experiments/{id}/result_cells/` |
| `llma-offline-experiment-result-payload-get` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_experiments/{id}/results/{result_id}/payload/` |
| `llma-offline-experiment-result-payload-update` | no product: evaluations of AI calls |  | `PATCH …/ai_observability/offline_experiments/{id}/results/{result_id}/payload/` |
| `llma-offline-experiment-result-update` | no product: evaluations of AI calls |  | `PATCH …/ai_observability/offline_experiments/{id}/results/{result_id}/` |
| `llma-offline-experiment-score-preview` | no product: evaluations of AI calls |  | `POST …/ai_observability/offline_experiments/{id}/score_previews/` |
| `llma-offline-experiment-scorer-summary-list` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_experiments/{id}/scorer_summaries/` |
| `llma-offline-experiment-update` | no product: evaluations of AI calls |  | `PATCH …/ai_observability/offline_experiments/{id}/` |
| `llma-offline-experiment-upload` | no product: evaluations of AI calls |  | `POST …/ai_observability/offline_experiments/{id}/upload/` |
| `llma-offline-scorer-history` | no product: evaluations of AI calls |  | `GET …/ai_observability/offline_scorers/{id}/history/` |
| `llma-parser-recipe-create` | no product: clusters, reviews, provider keys and summaries of AI traces |  | by its own code |
| `llma-parser-recipe-reference` | no product: clusters, reviews, provider keys and summaries of AI traces |  | by its own code |
| `llma-personal-spend` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET /api/llm_analytics/@me/spend/` |
| `llma-prompt-create` | works | yes | `POST …/llm_prompts/` |
| `llma-prompt-duplicate` | works | yes | `POST …/llm_prompts/name/{prompt_name}/duplicate/` |
| `llma-prompt-get` | works | yes | `GET …/llm_prompts/name/{prompt_name}/` |
| `llma-prompt-label-delete` | works | yes | `DELETE …/llm_prompts/name/{prompt_name}/labels/{label_name}/` |
| `llma-prompt-label-set` | works | yes | `PUT …/llm_prompts/name/{prompt_name}/labels/{label_name}/` |
| `llma-prompt-list` | works | yes | `GET …/llm_prompts/` |
| `llma-prompt-update` | works | yes | `PATCH …/llm_prompts/name/{prompt_name}/` |
| `llma-provider-key-get` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/provider_keys/{id}/` |
| `llma-provider-key-list` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/provider_keys/` |
| `llma-review-queue-create` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `POST …/llm_analytics/review_queues/` |
| `llma-review-queue-delete` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `DELETE …/llm_analytics/review_queues/{id}/` |
| `llma-review-queue-get` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/review_queues/{id}/` |
| `llma-review-queue-item-create` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `POST …/llm_analytics/review_queue_items/` |
| `llma-review-queue-item-delete` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `DELETE …/llm_analytics/review_queue_items/{id}/` |
| `llma-review-queue-item-get` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/review_queue_items/{id}/` |
| `llma-review-queue-item-list` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/review_queue_items/` |
| `llma-review-queue-item-update` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `PATCH …/llm_analytics/review_queue_items/{id}/` |
| `llma-review-queue-list` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/review_queues/` |
| `llma-review-queue-update` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `PATCH …/llm_analytics/review_queues/{id}/` |
| `llma-score-definition-create` | no product: evaluations of AI calls |  | `POST …/llm_analytics/score_definitions/` |
| `llma-score-definition-get` | no product: evaluations of AI calls |  | `GET …/llm_analytics/score_definitions/{id}/` |
| `llma-score-definition-list` | no product: evaluations of AI calls |  | `GET …/llm_analytics/score_definitions/` |
| `llma-score-definition-new-version` | no product: evaluations of AI calls |  | `POST …/llm_analytics/score_definitions/{id}/new_version/` |
| `llma-score-definition-update` | no product: evaluations of AI calls |  | `PATCH …/llm_analytics/score_definitions/{id}/` |
| `llma-score-definition-validate` \* | no product: evaluations of AI calls |  | `POST …/llm_analytics/score_definitions/validate_composition/` |
| `llma-score-definition-version-get` | no product: evaluations of AI calls |  | `GET …/llm_analytics/score_definitions/{id}/versions/{version_id}/` |
| `llma-score-definition-version-list` | no product: evaluations of AI calls |  | `GET …/llm_analytics/score_definitions/{id}/versions/` |
| `llma-summarization-create` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `POST …/llm_analytics/summarization/` |
| `llma-trace-review-create` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `POST …/llm_analytics/trace_reviews/` |
| `llma-trace-review-delete` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `DELETE …/llm_analytics/trace_reviews/{id}/` |
| `llma-trace-review-get` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/trace_reviews/{id}/` |
| `llma-trace-review-list` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `GET …/llm_analytics/trace_reviews/` |
| `llma-trace-review-update` | no product: clusters, reviews, provider keys and summaries of AI traces |  | `PATCH …/llm_analytics/trace_reviews/{id}/` |
| `query-llm-trace` | works | yes | `POST …/query/` |
| `query-llm-traces-list` | works | yes | `POST …/query/` |

## logs

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `logs-alerts-create` | fixed | yes | `POST …/logs/alerts/` |
| `logs-alerts-destinations-create` | fixed | yes | `POST …/logs/alerts/{id}/destinations/` |
| `logs-alerts-destinations-delete-create` | fixed | yes | `POST …/logs/alerts/{id}/destinations/delete/` |
| `logs-alerts-destroy` | fixed | yes | `DELETE …/logs/alerts/{id}/` |
| `logs-alerts-events-list` | fixed | yes | `GET …/logs/alerts/{id}/events/` |
| `logs-alerts-list` | fixed | yes | `GET …/logs/alerts/` |
| `logs-alerts-partial-update` | fixed | yes | `PATCH …/logs/alerts/{id}/` |
| `logs-alerts-retrieve` | fixed | yes | `GET …/logs/alerts/{id}/` |
| `logs-alerts-simulate-create` | fixed | yes | `POST …/logs/alerts/simulate/` |
| `logs-anomalies-scan` \* | works | yes | `POST …/logs/anomalies/scan/` |
| `logs-anomalies-series-bands` \* | works | yes | `POST …/logs/anomalies/series_bands/` |
| `logs-attribute-values-list` | works | yes | `GET …/logs/values/` |
| `logs-attributes-list` | works | yes | `GET …/logs/attributes/` |
| `logs-context` \* | works | yes | `POST …/logs/context/` |
| `logs-count` | works | yes | `POST …/logs/count/` |
| `logs-count-ranges` | works | yes | `POST …/logs/count-ranges/` |
| `logs-facet-values-create` | works | yes | `POST …/logs/facet_values/` |
| `logs-group-by` | works | yes | `POST …/logs/group-by/` |
| `logs-impact` | works | yes | `POST …/logs/impact/` |
| `logs-patterns` | works | yes | `POST …/logs/patterns/` |
| `logs-patterns-diff` | works | yes | `POST …/logs/patterns_diff/` |
| `logs-services-create` | works | yes | `POST …/logs/services/` |
| `logs-sparkline-query` | works | yes | `POST …/logs/sparkline/` |
| `query-logs` | works | yes | `POST …/logs/query/` |

## managed migrations

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `managed-migrations-support-get` | no product: managed migrations |  | `GET /api/managed_migrations_support/{id}/` |
| `managed-migrations-support-list` | no product: managed migrations |  | `GET /api/managed_migrations_support/` |

## marketing analytics

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `marketing-analytics-conversion-goals` \* | no product: marketing analytics |  | `GET …/marketing_analytics/conversion_goals/` |
| `marketing-analytics-conversion-recommendations` \* | no product: marketing analytics |  | `GET …/marketing_analytics/conversion_recommendations/` |
| `marketing-analytics-create-conversion-goal` \* | no product: marketing analytics |  | `POST …/marketing_analytics/conversion_goals/create/` |
| `marketing-analytics-data-sources` \* | no product: marketing analytics |  | `GET …/marketing_analytics/data_sources/` |
| `marketing-analytics-delete-conversion-goal` \* | no product: marketing analytics |  | `DELETE …/marketing_analytics/conversion_goals/{conversion_goal_id}/delete/` |
| `marketing-analytics-diagnose` \* | no product: marketing analytics |  | `GET …/marketing_analytics/diagnose/` |
| `marketing-analytics-explain-conversion-goal` \* | no product: marketing analytics |  | `GET …/marketing_analytics/explain_conversion_goal/` |
| `marketing-analytics-setup-plan` | no product: marketing analytics |  | `GET …/marketing_analytics/setup_plan/` |
| `marketing-analytics-start-conversion-recommendations` \* | no product: marketing analytics |  | `POST …/marketing_analytics/conversion_recommendations/start/` |
| `marketing-analytics-suggest-conversion-goals` \* | no product: marketing analytics |  | `GET …/marketing_analytics/suggest_conversion_goals/` |
| `marketing-analytics-suggest-utm-mappings` \* | no product: marketing analytics |  | `GET …/marketing_analytics/suggest_utm_mappings/` |
| `marketing-analytics-update-conversion-goal` \* | no product: marketing analytics |  | `PATCH …/marketing_analytics/conversion_goals/{conversion_goal_id}/update/` |
| `marketing-analytics-utm-audit` \* | no product: marketing analytics |  | `GET …/marketing_analytics/utm_audit/` |
| `query-marketing-recommendations` | no product: marketing analytics |  | `POST …/query/` |

## mcp analytics

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `mcp-analytics-intent-clusters-recompute` \* | no product: analytics of MCP servers |  | `POST …/mcp_analytics/intent_clusters/recompute/` |
| `mcp-analytics-intent-clusters-retrieve` \* | no product: analytics of MCP servers |  | `GET …/mcp_analytics/intent_clusters/` |
| `mcp-analytics-sessions-generate-intent` | no product: analytics of MCP servers |  | `POST …/mcp_analytics/sessions/{id}/generate_intent/` |
| `mcp-analytics-sessions-list` | no product: analytics of MCP servers |  | `GET …/mcp_analytics/sessions/` |
| `mcp-analytics-sessions-tool-calls` | no product: analytics of MCP servers |  | `GET …/mcp_analytics/sessions/{id}/tool_calls/` |
| `mcp-missing-capability-report` | no product: a store of MCP servers |  | `POST …/mcp_analytics/missing_capabilities/` |
| `query-mcp-harness-breakdown` | no product: analytics of MCP servers |  | `POST …/query/` |
| `query-mcp-missing-capabilities` | no product: analytics of MCP servers |  | `POST …/query/` |
| `query-mcp-tool-daily-stats` | no product: analytics of MCP servers |  | `POST …/query/` |
| `query-mcp-tool-descriptions` | no product: analytics of MCP servers |  | `POST …/query/` |
| `query-mcp-tool-failure-occurrences` | no product: analytics of MCP servers |  | `POST …/query/` |
| `query-mcp-tool-failures` | no product: analytics of MCP servers |  | `POST …/query/` |
| `query-mcp-tool-neighbors` | no product: analytics of MCP servers |  | `POST …/query/` |
| `query-mcp-tool-sample-intents` | no product: analytics of MCP servers |  | `POST …/query/` |
| `query-mcp-tool-stats` | no product: analytics of MCP servers |  | `POST …/query/` |
| `query-mcp-tool-top-users` | no product: analytics of MCP servers |  | `POST …/query/` |

## mcp store

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `mcp-connection-tools-list` | no product: a store of MCP servers |  | `GET …/mcp_server_installations/{id}/tools/` |
| `mcp-connections-list` | no product: a store of MCP servers |  | `GET …/mcp_server_installations/` |

## messaging

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `message-categories-create` | no product: messaging |  | `POST …/messaging_categories/` |
| `message-categories-get` | no product: messaging |  | `GET …/messaging_categories/{id}/` |
| `message-categories-list` | no product: messaging |  | `GET …/messaging_categories/` |
| `message-categories-update` | no product: messaging |  | `PATCH …/messaging_categories/{id}/` |
| `opt-outs-add` | no product: messaging |  | `POST …/messaging_preferences/bulk_add_opt_outs/` |
| `opt-outs-list` | no product: messaging |  | `GET …/messaging_preferences/opt_outs/` |
| `opt-outs-remove` | no product: messaging |  | `POST …/messaging_preferences/remove_opt_out/` |
| `provider-imports-create` | no product: messaging |  | `POST …/messaging_provider_imports/` |
| `provider-imports-get` | no product: messaging |  | `GET …/messaging_provider_imports/{id}/` |
| `provider-imports-list` | no product: messaging |  | `GET …/messaging_provider_imports/` |
| `provider-imports-providers` | no product: messaging |  | `GET …/messaging_provider_imports/providers/` |
| `supabase-auth-emails-settings-get` | no product: messaging |  | `GET …/messaging_supabase_auth_emails/settings/` |
| `supabase-auth-emails-settings-update` | no product: messaging |  | `PATCH …/messaging_supabase_auth_emails/settings/` |
| `supabase-auth-emails-starter-templates-create` | no product: messaging |  | `POST …/messaging_supabase_auth_emails/starter_templates/` |
| `suppressions-add` | no product: messaging |  | `POST …/messaging_suppressions/bulk_add_suppressions/` |
| `suppressions-list` | no product: messaging |  | `GET …/messaging_suppressions/suppressions/` |
| `suppressions-remove` | no product: messaging |  | `POST …/messaging_suppressions/bulk_remove_suppressions/` |

## metrics

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `characterize-metric-anomaly` | no product: metrics |  | `POST …/metrics/characterize/` |
| `metric-attribute-values-list` | no product: metrics |  | `GET …/metrics/attribute_values/` |
| `metric-attributes-list` | no product: metrics |  | `GET …/metrics/attributes/` |
| `metric-names-list` | no product: metrics |  | `GET …/metrics/values/` |
| `metrics-dashboard-panels-validate` \* | no product: metrics |  | `POST …/metrics/dashboard_imports/validate/` |
| `query-metrics` | no product: metrics |  | `POST …/metrics/query/` |

## notebooks

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `notebooks-add-cell` | no product: notebooks |  | `POST …/notebooks/{short_id}/collab/markdown_save/`, `POST …/notebooks/{short_id}/sql_v2/run/`, `GET …/notebooks/{short_id}/sql_v2/runs/{run_id}/` |
| `notebooks-app-get` \* | no product: notebooks |  | `GET …/notebooks/{short_id}/` |
| `notebooks-app-update` \* | no product: notebooks |  | `PATCH …/notebooks/{short_id}/` |
| `notebooks-compute-options` | no product: notebooks |  | `GET …/notebooks/kernel/compute_options/` |
| `notebooks-configure-compute` | no product: notebooks |  | `POST …/notebooks/{short_id}/kernel/config/` |
| `notebooks-create-markdown` | no product: notebooks |  | `POST …/notebooks/` |
| `notebooks-delete-cell` | no product: notebooks |  | `POST …/notebooks/{short_id}/collab/markdown_save/` |
| `notebooks-destroy` | no product: notebooks |  | `PATCH …/notebooks/{short_id}/` |
| `notebooks-get` | no product: notebooks |  | `GET …/notebooks/{short_id}/sql_v2/state/` |
| `notebooks-list` | no product: notebooks |  | `GET …/notebooks/` |
| `notebooks-list-frames` | no product: notebooks |  | `GET …/notebooks/{short_id}/kernel/status/` |
| `notebooks-partial-update` \* | no product: notebooks |  | `PATCH …/notebooks/{short_id}/` |
| `notebooks-run` | no product: notebooks |  | `POST …/notebooks/{short_id}/collab/markdown_save/`, `POST …/notebooks/{short_id}/runs/`, `GET …/notebooks/{short_id}/runs/{run_id}/`, `GET …/notebooks/{short_id}/sql_v2/runs/{run_id}/` |
| `notebooks-run-cell` | no product: notebooks |  | `POST …/notebooks/{short_id}/collab/markdown_save/`, `POST …/notebooks/{short_id}/sql_v2/run/`, `GET …/notebooks/{short_id}/sql_v2/runs/{run_id}/` |
| `notebooks-run-cell-interrupt` | no product: notebooks |  | `POST …/notebooks/{short_id}/sql_v2/runs/{run_id}/interrupt/` |
| `notebooks-run-cell-result` | no product: notebooks |  | `GET …/notebooks/{short_id}/sql_v2/runs/{run_id}/` |
| `notebooks-run-status` | no product: notebooks |  | `POST …/notebooks/{short_id}/collab/markdown_save/`, `GET …/notebooks/{short_id}/runs/{run_id}/`, `GET …/notebooks/{short_id}/sql_v2/runs/{run_id}/` |
| `notebooks-set-variables` | no product: notebooks |  | `PATCH …/notebooks/{short_id}/` |
| `notebooks-update-cell` | no product: notebooks |  | `POST …/notebooks/{short_id}/collab/markdown_save/`, `POST …/notebooks/{short_id}/sql_v2/run/`, `GET …/notebooks/{short_id}/sql_v2/runs/{run_id}/` |
| `notebooks-widget-attach` | no product: notebooks |  | `POST …/notebooks/{short_id}/widgets/{node_id}/attach/` |
| `notebooks-widget-cancel` | no product: notebooks |  | `POST …/notebooks/{short_id}/widgets/{node_id}/cancel/` |
| `notebooks-widget-generate` | no product: notebooks |  | `POST …/notebooks/{short_id}/widgets/{node_id}/generate/` |
| `notebooks-widget-status` | no product: notebooks |  | `GET …/notebooks/{short_id}/widgets/{node_id}/status/` |
| `reusable-widgets-list` | no product: notebooks |  | `GET …/notebook_widgets/` |
| `reusable-widgets-retrieve` | no product: notebooks |  | `GET …/notebook_widgets/{id}/` |

## persons

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `persons-bulk-delete` | works | yes | `POST …/persons/bulk_delete/` |
| `persons-cohorts-retrieve` | fixed | yes | `GET …/persons/cohorts/` |
| `persons-list` | works | yes | `GET …/persons/` |
| `persons-property-delete` | works | yes | `POST …/persons/{id}/delete_property/` |
| `persons-property-set` | works | yes | `POST …/persons/{id}/update_property/` |
| `persons-retrieve` | works | yes | `GET …/persons/{id}/` |
| `persons-values-retrieve` | works | yes | `GET …/persons/values/` |

## platform features

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `advanced-activity-logs-filters` | fixed | yes | `GET …/advanced_activity_logs/available_filters/` |
| `advanced-activity-logs-list` | fixed | yes | `GET …/advanced_activity_logs/` |
| `approval-policies-list` | no product: approvals of changes |  | `GET …/approval_policies/` |
| `approval-policy-get` | no product: approvals of changes |  | `GET …/approval_policies/{id}/` |
| `change-request-get` | no product: approvals of changes |  | `GET …/change_requests/{id}/` |
| `change-requests-approve-execute` | no product: approvals of changes |  | `POST …/change_requests/{id}/approve/` |
| `change-requests-approve-prepare` | no product: approvals of changes |  | by its own code |
| `change-requests-list` | no product: approvals of changes |  | `GET …/change_requests/` |
| `change-requests-reject-execute` | no product: approvals of changes |  | `POST …/change_requests/{id}/reject/` |
| `change-requests-reject-prepare` | no product: approvals of changes |  | by its own code |
| `comment-count` | works | yes | `GET …/comments/count/` |
| `comment-get` | works | yes | `GET …/comments/{id}/` |
| `comment-thread` | fixed | yes | `GET …/comments/{id}/thread/` |
| `comments-create` | works | yes | `POST …/comments/` |
| `comments-link-slack-thread-execute` \* | not here: We have no Slack app, only incoming webhooks |  | `POST …/comments/link_slack_thread/` |
| `comments-link-slack-thread-prepare` \* | not here: We have no Slack app, only incoming webhooks |  | by its own code |
| `comments-list` | works | yes | `GET …/comments/` |
| `comments-send-to-slack-execute` \* | not here: We have no Slack app, only incoming webhooks |  | `POST …/comments/{id}/send_to_slack/` |
| `comments-send-to-slack-prepare` \* | not here: We have no Slack app, only incoming webhooks |  | by its own code |
| `comments-unlink-slack-thread-execute` \* | not here: We have no Slack app, only incoming webhooks |  | `POST …/comments/{id}/unlink_slack_thread/` |
| `comments-unlink-slack-thread-prepare` \* | not here: We have no Slack app, only incoming webhooks |  | by its own code |
| `org-member-get-github-login` | fixed |  | `GET …/members/{user__uuid}/github_login/` |
| `org-members-list` | works | yes | `GET …/members/` |
| `organization-create` | works |  | `POST /api/organizations/` |
| `organization-enforce-2fa-execute` | works |  | `PATCH …/` |
| `organization-enforce-2fa-prepare` | works |  | by its own code |
| `organization-get` | works | yes | `GET …/` |
| `organizations-list` | works | yes | `GET /api/organizations/` |
| `role-get` | no product: roles |  | `GET …/roles/{id}/` |
| `role-members-list` | no product: roles |  | `GET …/roles/{role_id}/role_memberships/` |
| `roles-list` | no product: roles |  | `GET …/roles/` |
| `user-home-settings-get` | fixed | yes | `GET /api/user_home_settings/{uuid}/` |
| `user-home-settings-update` | fixed | yes | `PATCH /api/user_home_settings/{uuid}/` |

## posthog ai

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `conversations-list` | no product: support conversations |  | `GET …/conversations/` |
| `conversations-retrieve` | no product: support conversations |  | `GET …/conversations/{conversation}/` |

## product analytics

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `elements-stats-retrieve` | fixed | yes | `GET …/elements/stats/` |
| `events-retention-deletion-count` | fixed | yes | `GET …/events_retention/deletion_count/` |
| `events-retention-get` | fixed | yes | `GET …/events_retention/` |
| `events-retention-update-execute` | fixed | yes | `POST …/events_retention/` |
| `events-retention-update-prepare` | works |  | by its own code |
| `insight-create` | works | yes | `POST …/insights/` |
| `insight-delete` | works | yes | `PATCH …/insights/{id}/` |
| `insight-get` | works | yes | `GET …/insights/{id}/` |
| `insight-trust-check` \* | fixed | yes | `GET …/insights/{id}/data_checks/`, `POST …/insights/data_checks/` |
| `insight-update` | works | yes | `PATCH …/insights/{id}/` |
| `insights-activity-retrieve` | works | yes | `GET …/insights/{id}/activity/` |
| `insights-all-activity-retrieve` | works | yes | `GET …/insights/activity/` |
| `insights-list` | works | yes | `GET …/insights/` |
| `insights-trending-retrieve` | fixed | yes | `GET …/insights/trending/` |
| `organization-events-retention-deletion-count` | not here: Each project has its own time to keep events, and the organization has none |  | `GET …/events_retention_setting/deletion_count/` |
| `organization-events-retention-get` | not here: Each project has its own time to keep events, and the organization has none |  | `GET …/events_retention_setting/` |
| `organization-events-retention-update-execute` | not here: Each project has its own time to keep events, and the organization has none |  | `POST …/events_retention_setting/` |
| `organization-events-retention-update-prepare` | not here: Each project has its own time to keep events, and the organization has none |  | by its own code |

## release

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `release-create` \* | no product: releases |  | `POST …/releases/` |
| `release-delete` \* | no product: releases |  | `DELETE …/releases/{id}/` |
| `release-get` \* | no product: releases |  | `GET …/releases/{id}/` |
| `release-merge` \* | no product: releases |  | `POST …/releases/{id}/merge/` |
| `release-update` \* | no product: releases |  | `PATCH …/releases/{id}/` |
| `releases-list` \* | no product: releases |  | `GET …/releases/catalog_releases/` |
| `releases-suggest-for-flag` \* | no product: releases |  | `GET …/releases/flag_suggestions/` |

## reminders

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `reminder-create` | fixed | yes | `POST /api/reminders/` |
| `reminder-delete` | fixed | yes | `PATCH /api/reminders/{id}/` |
| `reminder-get` | fixed |  | `GET /api/reminders/{id}/` |
| `reminder-update` | fixed | yes | `PATCH /api/reminders/{id}/` |
| `reminders-list` | fixed | yes | `GET /api/reminders/` |

## replay

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `query-session-recordings-list` | fixed | yes | `POST …/query/` |
| `session-recording-bulk-delete` | works | yes | `POST …/session_recordings/bulk_delete/` |
| `session-recording-console-logs-list` \* | fixed | yes | `GET …/session_recordings/{id}/console_logs/` |
| `session-recording-delete` | works | yes | `DELETE …/session_recordings/{id}/` |
| `session-recording-get` | works | yes | `GET …/session_recordings/{id}/` |
| `session-recording-playlist-create` | fixed | yes | `POST …/session_recording_playlists/` |
| `session-recording-playlist-get` | fixed | yes | `GET …/session_recording_playlists/{short_id}/` |
| `session-recording-playlist-update` | fixed | yes | `PATCH …/session_recording_playlists/{short_id}/` |
| `session-recording-playlists-list` | fixed | yes | `GET …/session_recording_playlists/` |

## replay vision

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `vision-alerts-create` | no product: AI that watches recordings |  | `POST …/vision/alerts/` |
| `vision-alerts-delete` | no product: AI that watches recordings |  | `DELETE …/vision/alerts/{id}/` |
| `vision-alerts-destinations-create` | no product: AI that watches recordings |  | `POST …/vision/alerts/{id}/destinations/` |
| `vision-alerts-destinations-delete` | no product: AI that watches recordings |  | `POST …/vision/alerts/{id}/destinations/delete/` |
| `vision-alerts-events-list` | no product: AI that watches recordings |  | `GET …/vision/alerts/{id}/events/` |
| `vision-alerts-get` | no product: AI that watches recordings |  | `GET …/vision/alerts/{id}/` |
| `vision-alerts-list` | no product: AI that watches recordings |  | `GET …/vision/alerts/` |
| `vision-alerts-reset` | no product: AI that watches recordings |  | `POST …/vision/alerts/{id}/reset/` |
| `vision-alerts-update` | no product: AI that watches recordings |  | `PATCH …/vision/alerts/{id}/` |
| `vision-groups-get` | no product: AI that watches recordings |  | `GET …/vision/groups/{id}/` |
| `vision-groups-list` | no product: AI that watches recordings |  | `GET …/vision/groups/` |
| `vision-observations-create-task` | no product: AI that watches recordings |  | `POST …/vision/observations/{id}/create_task/` |
| `vision-observations-get` | no product: AI that watches recordings |  | `GET …/vision/observations/{id}/` |
| `vision-observations-label-create` | no product: AI that watches recordings |  | `POST …/vision/observations/{id}/label/` |
| `vision-observations-label-delete` | no product: AI that watches recordings |  | `DELETE …/vision/observations/{id}/label/` |
| `vision-observations-list` | no product: AI that watches recordings |  | `GET …/vision/observations/` |
| `vision-observations-retry` | no product: AI that watches recordings |  | `POST …/vision/observations/{id}/retry/` |
| `vision-observations-search` | no product: AI that watches recordings |  | `GET …/vision/observations/search/` |
| `vision-observations-signal-reports-list` | no product: AI that watches recordings |  | `GET …/vision/observations/{id}/signal_reports/` |
| `vision-quota-get` | no product: AI that watches recordings |  | `GET …/vision/quota/` |
| `vision-quota-spend-series-get` | no product: AI that watches recordings |  | `GET …/vision/quota/spend_series/` |
| `vision-requests-create` | no product: AI that watches recordings |  | `POST …/vision/requests/` |
| `vision-requests-get` | no product: AI that watches recordings |  | `GET …/vision/requests/{id}/` |
| `vision-scanners-affected-cohort-create` | no product: AI that watches recordings |  | `POST …/vision/scanners/{id}/affected_cohort/` |
| `vision-scanners-backfills-cancel` | no product: AI that watches recordings |  | `POST …/vision/scanners/{scanner_id}/backfills/{id}/cancel/` |
| `vision-scanners-backfills-create` | no product: AI that watches recordings |  | `POST …/vision/scanners/{scanner_id}/backfills/` |
| `vision-scanners-backfills-estimate` | no product: AI that watches recordings |  | `POST …/vision/scanners/{scanner_id}/backfills/estimate/` |
| `vision-scanners-backfills-get` | no product: AI that watches recordings |  | `GET …/vision/scanners/{scanner_id}/backfills/{id}/` |
| `vision-scanners-backfills-list` | no product: AI that watches recordings |  | `GET …/vision/scanners/{scanner_id}/backfills/` |
| `vision-scanners-backfills-resume` | no product: AI that watches recordings |  | `POST …/vision/scanners/{scanner_id}/backfills/{id}/resume/` |
| `vision-scanners-counts` | no product: AI that watches recordings |  | `GET …/vision/scanners/stats/` |
| `vision-scanners-create` | no product: AI that watches recordings |  | `POST …/vision/scanners/` |
| `vision-scanners-dashboard-create` \* | no product: AI that watches recordings |  | `POST …/vision/scanners/{id}/create_dashboard/` |
| `vision-scanners-delete` | no product: AI that watches recordings |  | `DELETE …/vision/scanners/{id}/` |
| `vision-scanners-draft` | no product: AI that watches recordings |  | `POST …/vision/scanners/draft/` |
| `vision-scanners-duplicate` | no product: AI that watches recordings |  | `POST …/vision/scanners/{id}/duplicate/` |
| `vision-scanners-estimate` | no product: AI that watches recordings |  | `POST …/vision/scanners/estimate/` |
| `vision-scanners-get` | no product: AI that watches recordings |  | `GET …/vision/scanners/{id}/` |
| `vision-scanners-highlight-feed` | no product: AI that watches recordings |  | `GET …/vision/scanners/highlight_feed/` |
| `vision-scanners-impact-get` | no product: AI that watches recordings |  | `GET …/vision/scanners/{id}/impact/` |
| `vision-scanners-inline-scan` | no product: AI that watches recordings |  | `POST …/vision/scanners/inline_scan/` |
| `vision-scanners-list` | no product: AI that watches recordings |  | `GET …/vision/scanners/` |
| `vision-scanners-observations-get` | no product: AI that watches recordings |  | `GET …/vision/scanners/{scanner_id}/observations/{id}/` |
| `vision-scanners-observations-list` | no product: AI that watches recordings |  | `GET …/vision/scanners/{scanner_id}/observations/` |
| `vision-scanners-observations-stats` | no product: AI that watches recordings |  | `GET …/vision/scanners/{scanner_id}/observations/stats/` |
| `vision-scanners-scan-session` | no product: AI that watches recordings |  | `POST …/vision/scanners/{id}/observe/` |
| `vision-scanners-scan-sessions` | no product: AI that watches recordings |  | `POST …/vision/scanners/{id}/bulk_observe/` |
| `vision-scanners-scout-reports-get` | no product: AI that watches recordings |  | `GET …/vision/scanners/{scanner_id}/scout_reports/{id}/` |
| `vision-scanners-scout-reports-list` | no product: AI that watches recordings |  | `GET …/vision/scanners/{scanner_id}/scout_reports/` |
| `vision-scanners-scouts-create` | no product: AI that watches recordings |  | `POST …/vision/scanners/{scanner_id}/scouts/` |
| `vision-scanners-scouts-templates-list` | no product: AI that watches recordings |  | `GET …/vision/scanners/{scanner_id}/scouts/templates/` |
| `vision-scanners-self-driving-stats` | no product: AI that watches recordings |  | `GET …/vision/scanners/{id}/self_driving_stats/` |
| `vision-scanners-update` | no product: AI that watches recordings |  | `PATCH …/vision/scanners/{id}/` |
| `vision-scanners-variants-list` | no product: AI that watches recordings |  | `GET …/vision/scanners/{scanner_id}/variants/` |
| `vision-themes-get` | no product: AI that watches recordings |  | `GET …/vision/themes/{id}/` |
| `vision-themes-list` | no product: AI that watches recordings |  | `GET …/vision/themes/` |

## reverse proxy

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `proxy-create` | no product: a managed reverse proxy |  | `POST …/proxy_records/` |
| `proxy-delete` | no product: a managed reverse proxy |  | `DELETE …/proxy_records/{id}/` |
| `proxy-diagnose` | no product: a managed reverse proxy |  | `POST …/proxy_records/{id}/diagnose/` |
| `proxy-get` | no product: a managed reverse proxy |  | `GET …/proxy_records/{id}/` |
| `proxy-list` | no product: a managed reverse proxy |  | `GET …/proxy_records/` |
| `proxy-retry` | no product: a managed reverse proxy |  | `POST …/proxy_records/{id}/retry/` |

## signals

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `activity-summary-get` \* | no product: signals, scouts and their inbox |  | `GET …/signals/activity_summary/` |
| `activity-summary-search` \* | no product: signals, scouts and their inbox |  | `GET …/signals/activity_summary_members/search/` |
| `activity-summary-versions-list` \* | no product: signals, scouts and their inbox |  | `GET …/signals/activity_summary/versions/` |
| `anomaly-insight-get` \* | no product: signals, scouts and their inbox |  | `GET …/signals/anomalies/insight/` |
| `anomaly-search` \* | no product: signals, scouts and their inbox |  | `GET …/signals/anomalies/search/` |
| `inbox-monitor-pr` \* | no product: signals, scouts and their inbox |  | `POST …/signals/monitor_pr/` |
| `inbox-my-settings-get` | no product: signals, scouts and their inbox |  | `GET /api/users/{user_id}/signal_autonomy/` |
| `inbox-my-settings-update` | no product: signals, scouts and their inbox |  | `POST /api/users/{user_id}/signal_autonomy/` |
| `inbox-project-settings-get` | no product: signals, scouts and their inbox |  | `GET …/signals/config/` |
| `inbox-project-settings-update` | no product: signals, scouts and their inbox |  | `POST …/signals/config/` |
| `inbox-ranking-outcomes-list` | no product: signals, scouts and their inbox |  | `GET …/signals/reports/ranking_outcomes/` |
| `inbox-report-actions-list` \* | no product: signals, scouts and their inbox |  | `GET …/signals/reports/{id}/actions/` |
| `inbox-report-actions-run` \* | no product: signals, scouts and their inbox |  | `POST …/signals/reports/{id}/actions/run/` |
| `inbox-report-artefacts-create` | no product: signals, scouts and their inbox |  | `POST …/signals/reports/{report_id}/artefacts/` |
| `inbox-report-artefacts-delete` | no product: signals, scouts and their inbox |  | `DELETE …/signals/reports/{report_id}/artefacts/{id}/` |
| `inbox-report-artefacts-list` | no product: signals, scouts and their inbox |  | `GET …/signals/reports/{report_id}/artefacts/` |
| `inbox-report-artefacts-retrieve` | no product: signals, scouts and their inbox |  | `GET …/signals/reports/{report_id}/artefacts/{id}/` |
| `inbox-report-artefacts-update` | no product: signals, scouts and their inbox |  | `PATCH …/signals/reports/{report_id}/artefacts/{id}/` |
| `inbox-report-checks-list` | no product: signals, scouts and their inbox |  | `GET …/signals/reports/{report_id}/checks/` |
| `inbox-report-checks-replace` \* | no product: signals, scouts and their inbox |  | `POST …/signals/reports/{report_id}/checks/{id}/replace/` |
| `inbox-report-checks-retrieve` | no product: signals, scouts and their inbox |  | `GET …/signals/reports/{report_id}/checks/{id}/` |
| `inbox-report-reviewers-update` | no product: signals, scouts and their inbox |  | `PUT …/signals/reports/{id}/reviewers/` |
| `inbox-reports-bulk-set-state` | no product: signals, scouts and their inbox |  | `POST …/signals/reports/bulk-state/` |
| `inbox-reports-claim` | no product: signals, scouts and their inbox |  | `POST …/signals/reports/{id}/claim/` |
| `inbox-reports-create` | no product: signals, scouts and their inbox |  | `POST …/signals/reports/` |
| `inbox-reports-feedback-create` | no product: signals, scouts and their inbox |  | `POST …/signals/reports/{id}/feedback/` |
| `inbox-reports-for-me` \* | no product: signals, scouts and their inbox |  | `GET …/signals/reports/for_me/` |
| `inbox-reports-leave-reviewers` | no product: signals, scouts and their inbox |  | `POST …/signals/reports/{id}/reviewers/me/` |
| `inbox-reports-list` | no product: signals, scouts and their inbox |  | `GET …/signals/reports/` |
| `inbox-reports-merge` | no product: signals, scouts and their inbox |  | `POST …/signals/reports/{id}/merge/` |
| `inbox-reports-plan-step-dependencies-update` \* | no product: signals, scouts and their inbox |  | `PUT …/signals/reports/{id}/plan_steps/{step_id}/depends_on/` |
| `inbox-reports-plan-steps-add` \* | no product: signals, scouts and their inbox |  | `POST …/signals/reports/{id}/plan_steps/` |
| `inbox-reports-plan-steps-remove` \* | no product: signals, scouts and their inbox |  | `DELETE …/signals/reports/{id}/plan_steps/{step_id}/` |
| `inbox-reports-retrieve` | no product: signals, scouts and their inbox |  | `GET …/signals/reports/{id}/` |
| `inbox-reports-search` \* | no product: signals, scouts and their inbox |  | `GET …/signals/reports/search/` |
| `inbox-reports-set-state` | no product: signals, scouts and their inbox |  | `POST …/signals/reports/{id}/state/` |
| `inbox-reports-update` | no product: signals, scouts and their inbox |  | `PATCH …/signals/reports/{id}/` |
| `inbox-reviewer-exclusions-create` \* | no product: signals, scouts and their inbox |  | `POST …/signals/reviewer_exclusions/` |
| `inbox-reviewer-exclusions-get` \* | no product: signals, scouts and their inbox |  | `GET …/signals/reviewer_exclusions/{id}/` |
| `inbox-reviewer-exclusions-list` \* | no product: signals, scouts and their inbox |  | `GET …/signals/reviewer_exclusions/` |
| `inbox-reviewer-exclusions-revoke` \* | no product: signals, scouts and their inbox |  | `POST …/signals/reviewer_exclusions/{id}/revoke/` |
| `inbox-reviewer-exclusions-update` \* | no product: signals, scouts and their inbox |  | `PATCH …/signals/reviewer_exclusions/{id}/` |
| `inbox-source-configs-create` | no product: signals, scouts and their inbox |  | `POST …/signals/source_configs/` |
| `inbox-source-configs-list` | no product: signals, scouts and their inbox |  | `GET …/signals/source_configs/` |
| `inbox-source-configs-partial-update` | no product: signals, scouts and their inbox |  | `PATCH …/signals/source_configs/{id}/` |
| `inbox-source-configs-retrieve` | no product: signals, scouts and their inbox |  | `GET …/signals/source_configs/{id}/` |
| `inbox-source-configs-update` | no product: signals, scouts and their inbox |  | `PUT …/signals/source_configs/{id}/` |
| `inbox-source-filter-catalogs-list` \* | no product: signals, scouts and their inbox |  | `GET …/signals/source_configs/filter_catalogs/` |
| `inbox-source-filter-preview` \* | no product: signals, scouts and their inbox |  | `POST …/signals/source_configs/filter_preview/` |
| `inbox-steering-instructions-get` | no product: signals, scouts and their inbox |  | `GET …/signals/config/` |
| `inbox-steering-instructions-update` | no product: signals, scouts and their inbox |  | `POST …/signals/config/` |
| `inbox-usage-get` \* | no product: signals, scouts and their inbox |  | `GET …/signals/usage/` |
| `scout-check-record-result` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/check-result/` |
| `scout-config-create` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/` |
| `scout-config-delete` | no product: signals, scouts and their inbox |  | `DELETE …/signals/scout/configs/{id}/` |
| `scout-config-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/configs/` |
| `scout-config-precheck-test` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/{id}/precheck_test/` |
| `scout-config-retrieve` \* | no product: signals, scouts and their inbox |  | `GET …/signals/scout/configs/{id}/` |
| `scout-config-sync` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/sync/` |
| `scout-config-update` | no product: signals, scouts and their inbox |  | `PATCH …/signals/scout/configs/{id}/` |
| `scout-create` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/` |
| `scout-edit-report` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/edit-report/` |
| `scout-emit-report` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/emit-report/` |
| `scout-emit-signal` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/emit-signal/` |
| `scout-lighthouse-audit` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/lighthouse-audit/` |
| `scout-members-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/members/` |
| `scout-messages-list` \* | no product: signals, scouts and their inbox |  | `GET …/signals/scout/messages/` |
| `scout-metadata-get` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/metadata/current/` |
| `scout-monitoring-result-submit` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/monitoring_result/` |
| `scout-notes-create` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/notes/` |
| `scout-notes-delete` | no product: signals, scouts and their inbox |  | `DELETE …/signals/scout/notes/{id}/` |
| `scout-notes-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/notes/` |
| `scout-project-profile-get` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/project_profile/current/` |
| `scout-record-output` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/record-output/` |
| `scout-report-check-cancel` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/report-check-cancel/` |
| `scout-report-check-create` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/report-check-create/` |
| `scout-report-check-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/report-checks/` |
| `scout-report-checks-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/report-checks/` |
| `scout-report-discussions-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/report_discussions/` |
| `scout-rubric-generate` \* | no product: signals, scouts and their inbox |  | `POST …/signals/scout/rubrics/{id}/generate/` |
| `scout-rubric-get` \* | no product: signals, scouts and their inbox |  | `GET …/signals/scout/rubrics/{id}/` |
| `scout-rubric-save` \* | no product: signals, scouts and their inbox |  | `PUT …/signals/scout/rubrics/{id}/` |
| `scout-run-now` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/{id}/run/` |
| `scout-runs-emission-reports` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/{run_id}/emissions/reports/` |
| `scout-runs-emissions-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/{run_id}/emissions/` |
| `scout-runs-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/` |
| `scout-runs-recent-emissions` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/emissions/recent/` |
| `scout-runs-retrieve` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/{run_id}/` |
| `scout-scratchpad-discard` \* | no product: signals, scouts and their inbox |  | `POST …/signals/scout/scratchpad/discard/` |
| `scout-scratchpad-forget` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/scratchpad/forget/` |
| `scout-scratchpad-remember` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/scratchpad/` |
| `scout-scratchpad-search` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/scratchpad/` |
| `scout-send-message` \* | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/send_message/` |
| `scout-slack-channel-create` \* | no product: signals, scouts and their inbox |  | `POST …/signals/slack_channel_scouts/` |
| `scout-trial-archive` \* | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/{id}/trial_comparison_archive/` |
| `scout-trial-create` \* | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/{id}/trial/` |
| `scout-trial-get` \* | no product: signals, scouts and their inbox |  | `GET …/signals/scout/configs/{id}/trial_result/` |
| `scout-trial-list` \* | no product: signals, scouts and their inbox |  | `GET …/signals/scout/configs/{id}/trial_comparison_history/` |
| `scout-trial-report` \* | no product: signals, scouts and their inbox |  | `GET …/signals/scout/configs/{id}/trial_comparison_result/` |
| `scout-trial-resume` \* | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/{id}/trial_comparison_resume/` |
| `scout-trial-setup` \* | no product: signals, scouts and their inbox |  | `GET …/signals/scout/configs/{id}/trial_setup/` |
| `scout-trial-start` \* | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/{id}/trial_comparison/` |
| `self-driving-status-get` | no product: signals, scouts and their inbox |  | `GET …/signals/onboarding/` |
| `signals-scout-config-create` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/` |
| `signals-scout-config-delete` | no product: signals, scouts and their inbox |  | `DELETE …/signals/scout/configs/{id}/` |
| `signals-scout-config-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/configs/` |
| `signals-scout-config-sync` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/sync/` |
| `signals-scout-config-update` | no product: signals, scouts and their inbox |  | `PATCH …/signals/scout/configs/{id}/` |
| `signals-scout-edit-report` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/edit-report/` |
| `signals-scout-emit-report` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/emit-report/` |
| `signals-scout-emit-signal` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/runs/{run_id}/emit-signal/` |
| `signals-scout-members-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/members/` |
| `signals-scout-project-profile-get` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/project_profile/current/` |
| `signals-scout-run-now` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/configs/{id}/run/` |
| `signals-scout-runs-emission-reports` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/{run_id}/emissions/reports/` |
| `signals-scout-runs-emissions-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/{run_id}/emissions/` |
| `signals-scout-runs-list` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/` |
| `signals-scout-runs-recent-emissions` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/emissions/recent/` |
| `signals-scout-runs-retrieve` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/runs/{run_id}/` |
| `signals-scout-scratchpad-forget` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/scratchpad/forget/` |
| `signals-scout-scratchpad-remember` | no product: signals, scouts and their inbox |  | `POST …/signals/scout/scratchpad/` |
| `signals-scout-scratchpad-search` | no product: signals, scouts and their inbox |  | `GET …/signals/scout/scratchpad/` |

## skills

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `llma-skill-archive` | no product: skills |  | `POST …/llm_skills/name/{skill_name}/archive/` |
| `llma-skill-create` | no product: skills |  | `POST …/llm_skills/` |
| `llma-skill-duplicate` | no product: skills |  | `POST …/llm_skills/name/{skill_name}/duplicate/` |
| `llma-skill-file-create` | no product: skills |  | `POST …/llm_skills/name/{skill_name}/files/` |
| `llma-skill-file-delete` | no product: skills |  | `DELETE …/llm_skills/name/{skill_name}/files/{file_path}/` |
| `llma-skill-file-get` | no product: skills |  | `GET …/llm_skills/name/{skill_name}/files/{file_path}/` |
| `llma-skill-file-rename` | no product: skills |  | `POST …/llm_skills/name/{skill_name}/files-rename/` |
| `llma-skill-get` | no product: skills |  | `GET …/llm_skills/name/{skill_name}/` |
| `llma-skill-list` | no product: skills |  | `GET …/llm_skills/` |
| `llma-skill-update` | no product: skills |  | `PATCH …/llm_skills/name/{skill_name}/` |
| `skill-archive` | no product: skills |  | `POST …/llm_skills/name/{skill_name}/archive/` |
| `skill-create` | no product: skills |  | `POST …/llm_skills/` |
| `skill-duplicate` | no product: skills |  | `POST …/llm_skills/name/{skill_name}/duplicate/` |
| `skill-file-create` | no product: skills |  | `POST …/llm_skills/name/{skill_name}/files/` |
| `skill-file-delete` | no product: skills |  | `DELETE …/llm_skills/name/{skill_name}/files/{file_path}/` |
| `skill-file-get` | no product: skills |  | `GET …/llm_skills/name/{skill_name}/files/{file_path}/` |
| `skill-file-rename` | no product: skills |  | `POST …/llm_skills/name/{skill_name}/files-rename/` |
| `skill-get` | no product: skills |  | `GET …/llm_skills/name/{skill_name}/` |
| `skill-list` | no product: skills |  | `GET …/llm_skills/` |
| `skill-rename` | no product: skills |  | `POST …/llm_skills/name/{skill_name}/rename/` |
| `skill-store-install-command` | no product: skills |  | `POST …/llm_skills/marketplace/install-command/` |
| `skill-update` | no product: skills |  | `PATCH …/llm_skills/name/{skill_name}/` |

## sql

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `execute-sql` | fixed | yes | `POST …/mcp_tools/execute_sql/` |

## streamlit apps

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `streamlit-apps-create` \* | no product: Streamlit apps |  | `POST …/streamlit_apps/` |
| `streamlit-apps-delete` \* | no product: Streamlit apps |  | `DELETE …/streamlit_apps/{short_id}/` |
| `streamlit-apps-edit-source` \* | no product: Streamlit apps |  | `POST …/streamlit_apps/{short_id}/edit_source/` |
| `streamlit-apps-get` \* | no product: Streamlit apps |  | `GET …/streamlit_apps/{short_id}/` |
| `streamlit-apps-get-source` \* | no product: Streamlit apps |  | `GET …/streamlit_apps/{short_id}/source/` |
| `streamlit-apps-list` \* | no product: Streamlit apps |  | `GET …/streamlit_apps/` |
| `streamlit-apps-set-source` \* | no product: Streamlit apps |  | `POST …/streamlit_apps/{short_id}/create_version_from_source/` |
| `streamlit-apps-start` \* | no product: Streamlit apps |  | `POST …/streamlit_apps/{short_id}/start/` |
| `streamlit-apps-status` \* | no product: Streamlit apps |  | `GET …/streamlit_apps/{short_id}/status/` |
| `streamlit-apps-stop` \* | no product: Streamlit apps |  | `POST …/streamlit_apps/{short_id}/stop/` |
| `streamlit-apps-update` \* | no product: Streamlit apps |  | `PATCH …/streamlit_apps/{short_id}/` |
| `streamlit-apps-versions` \* | no product: Streamlit apps |  | `GET …/streamlit_apps/{short_id}/versions/` |

## subscriptions

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `subscriptions-create` | works | yes | `POST …/subscriptions/` |
| `subscriptions-delete` | works | yes | `PATCH …/subscriptions/{id}/` |
| `subscriptions-deliveries-list` | works | yes | `GET …/subscriptions/{subscription_id}/deliveries/` |
| `subscriptions-deliveries-retrieve` | fixed | yes | `GET …/subscriptions/{subscription_id}/deliveries/{id}/` |
| `subscriptions-list` | works | yes | `GET …/subscriptions/` |
| `subscriptions-partial-update` | works | yes | `PATCH …/subscriptions/{id}/` |
| `subscriptions-retrieve` | works | yes | `GET …/subscriptions/{id}/` |
| `subscriptions-summaries-list` \* | not here: A model of the server writes these texts, and ours calls none |  | `GET …/subscriptions/summaries/` |
| `subscriptions-test-delivery-create` | works | yes | `POST …/subscriptions/{id}/test-delivery/` |

## surveys

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `survey-create` | works | yes | `POST …/surveys/` |
| `survey-delete` | works | yes | `PATCH …/surveys/{id}/` |
| `survey-get` | works | yes | `GET …/surveys/{id}/` |
| `survey-launch` | works | yes | `POST …/surveys/{id}/launch/` |
| `survey-stats` | works | yes | `GET …/surveys/{id}/stats/` |
| `survey-stop` | works | yes | `POST …/surveys/{id}/stop/` |
| `survey-update` | works | yes | `PATCH …/surveys/{id}/` |
| `surveys-get-all` | works | yes | `GET …/surveys/` |
| `surveys-global-stats` | works | yes | `GET …/surveys/stats/` |
| `surveys-responses-list` | works | yes | `GET …/surveys/{id}/responses/` |
| `surveys-summarize-responses-create` | not here: A model of the server writes these texts, and ours calls none |  | `POST …/surveys/{id}/summarize_responses/` |

## tasks

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `channel-create` | no product: tasks for coding agents |  | `POST …/task_channels/` |
| `channel-instructions-retrieve` \* | no product: tasks for coding agents |  | `GET …/task_channels/{id}/instructions/` |
| `channel-instructions-update` \* | no product: tasks for coding agents |  | `PUT …/task_channels/{id}/instructions/` |
| `channel-list` | no product: tasks for coding agents |  | `GET …/task_channels/` |
| `channel-retrieve` | no product: tasks for coding agents |  | `GET …/task_channels/{id}/` |
| `inbox-repo-routing-rules-create` | no product: signals, scouts and their inbox |  | `POST …/tasks/repo_routing_rules/` |
| `inbox-repo-routing-rules-delete` | no product: signals, scouts and their inbox |  | `DELETE …/tasks/repo_routing_rules/{id}/` |
| `inbox-repo-routing-rules-list` | no product: signals, scouts and their inbox |  | `GET …/tasks/repo_routing_rules/` |
| `inbox-repo-routing-rules-update` | no product: signals, scouts and their inbox |  | `PATCH …/tasks/repo_routing_rules/{id}/` |
| `tasks-artifacts-list` | no product: tasks for coding agents |  | by its own code |
| `tasks-comments-list` | no product: tasks for coding agents |  | by its own code |
| `tasks-comments-retrieve` | no product: tasks for coding agents |  | by its own code |
| `tasks-config-agent-instructions-create` | no product: tasks for coding agents |  | `POST …/tasks/config/agent_instructions/` |
| `tasks-config-create` \* | no product: tasks for coding agents |  | `POST …/tasks/config/` |
| `tasks-config-list` | no product: tasks for coding agents |  | `GET …/tasks/config/` |
| `tasks-create` \* | no product: tasks for coding agents |  | `POST …/tasks/` |
| `tasks-create-and-run` \* | no product: tasks for coding agents |  | `POST …/tasks/` |
| `tasks-list` \* | no product: tasks for coding agents |  | `GET …/tasks/` |
| `tasks-me-config-agent-instructions-create` \* | no product: tasks for coding agents |  | `POST …/tasks/@me/config/agent_instructions/` |
| `tasks-me-config-create` \* | no product: tasks for coding agents |  | `POST …/tasks/@me/config/` |
| `tasks-me-config-list` \* | no product: tasks for coding agents |  | `GET …/tasks/@me/config/` |
| `tasks-models-retrieve` \* | no product: tasks for coding agents |  | `GET …/tasks/models/` |
| `tasks-retrieve` \* | no product: tasks for coding agents |  | `GET …/tasks/{id}/` |
| `tasks-run-create` \* | no product: tasks for coding agents |  | `POST …/tasks/{id}/run/` |
| `tasks-runs-list` \* | no product: tasks for coding agents |  | `GET …/tasks/{task_id}/runs/` |
| `tasks-runs-retrieve` \* | no product: tasks for coding agents |  | `GET …/tasks/{task_id}/runs/{id}/` |
| `tasks-runs-session-logs-retrieve` \* | no product: tasks for coding agents |  | `GET …/tasks/{task_id}/runs/{id}/log_entries/` |

## today

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `places-create` \* | no product: a page for today |  | `POST …/today/places/create/` |
| `places-delete` \* | no product: a page for today |  | `DELETE …/today/places/{place_id}/` |
| `places-display-update` \* | no product: a page for today |  | `PUT …/today/places/display/` |
| `places-icon-update` \* | no product: a page for today |  | `PUT …/today/places/{place_id}/icon/` |
| `places-icons-list` \* | no product: a page for today |  | `GET …/today/places/icons/` |
| `places-items-add` \* | no product: a page for today |  | `POST …/today/places/{place_id}/items/` |
| `places-items-move` \* | no product: a page for today |  | `POST …/today/places/{place_id}/items/{item_id}/move/` |
| `places-items-remove` \* | no product: a page for today |  | `DELETE …/today/places/{place_id}/items/{item_id}/` |
| `places-items-update` \* | no product: a page for today |  | `PATCH …/today/places/{place_id}/items/{item_id}/` |
| `places-list` \* | no product: a page for today |  | `GET …/today/places/` |
| `places-reset` \* | no product: a page for today |  | `POST …/today/places/reset/` |
| `places-update` \* | no product: a page for today |  | `PATCH …/today/places/{place_id}/` |

## tracing

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `apm-attribute-breakdown` \* | works | yes | `POST …/tracing/spans/attribute-breakdown/` |
| `apm-attribute-values-list` \* | works | yes | `GET …/tracing/spans/values/` |
| `apm-attributes-list` \* | works | yes | `GET …/tracing/spans/attributes/` |
| `apm-service-health` \* | works | yes | `POST …/tracing/spans/service_health/` |
| `apm-services-list` \* | works | yes | `GET …/tracing/spans/service-names/` |
| `apm-spans-aggregate` \* | works | yes | `POST …/tracing/spans/aggregate/` |
| `apm-spans-count` \* | works | yes | `POST …/tracing/spans/count/` |
| `apm-spans-duration-histogram` \* | works | yes | `POST …/tracing/spans/duration-histogram/` |
| `apm-spans-latency-heatmap` \* | works | yes | `POST …/tracing/spans/latency-heatmap/` |
| `apm-spans-sparkline` \* | works | yes | `POST …/tracing/spans/sparkline/` |
| `apm-spans-tree` \* | works | yes | `POST …/tracing/spans/tree/` |
| `apm-trace-get` \* | works | yes | `POST …/tracing/spans/trace/{trace_id}/` |
| `query-apm-spans` \* | works | yes | `POST …/tracing/spans/query/` |

## ui customization

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `ui-customization-describe` \* | no product: changes to the look of the app |  | `GET …/ui_customization/{context}/schema/` |
| `ui-customization-get` \* | no product: changes to the look of the app |  | `GET …/ui_customization/{context}/` |
| `ui-customization-reset` \* | no product: changes to the look of the app |  | `DELETE …/ui_customization/{context}/` |
| `ui-customization-set` \* | no product: changes to the look of the app |  | `PUT …/ui_customization/{context}/` |

## visual review

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `visual-review-repos-flakiness-retrieve` \* | no product: visual review |  | `GET …/visual_review/repos/{id}/flakiness/` |
| `visual-review-repos-list` \* | no product: visual review |  | `GET …/visual_review/repos/` |
| `visual-review-repos-partial-update` \* | no product: visual review |  | `PATCH …/visual_review/repos/{id}/` |
| `visual-review-repos-quarantine-create` \* | no product: visual review |  | `POST …/visual_review/repos/{id}/quarantine/{run_type}/` |
| `visual-review-repos-quarantine-expire-create` \* | no product: visual review |  | `POST …/visual_review/repos/{id}/quarantine/{run_type}/expire/` |
| `visual-review-repos-quarantine-list` \* | no product: visual review |  | `GET …/visual_review/repos/{id}/quarantine/` |
| `visual-review-repos-retrieve` \* | no product: visual review |  | `GET …/visual_review/repos/{id}/` |
| `visual-review-repos-runs-counts-retrieve` \* | no product: visual review |  | `GET …/visual_review/repos/{repo_id}/runs/counts/` |
| `visual-review-repos-runs-list` \* | no product: visual review |  | `GET …/visual_review/repos/{repo_id}/runs/` |
| `visual-review-repos-toleration-pileups-retrieve` \* | no product: visual review |  | `GET …/visual_review/repos/{id}/toleration-pileups/` |
| `visual-review-runs-approve-create` \* | no product: visual review |  | `POST …/visual_review/runs/{id}/approve/` |
| `visual-review-runs-clear-create` | no product: visual review |  | `POST …/visual_review/runs/{id}/clear/` |
| `visual-review-runs-counts-retrieve` \* | no product: visual review |  | `GET …/visual_review/runs/counts/` |
| `visual-review-runs-finalize-create` \* | no product: visual review |  | `POST …/visual_review/runs/{id}/finalize/` |
| `visual-review-runs-lift-on-merge-create` \* | no product: visual review |  | `POST …/visual_review/runs/{id}/lift_on_merge/` |
| `visual-review-runs-list` \* | no product: visual review |  | `GET …/visual_review/runs/` |
| `visual-review-runs-quarantine-lifts-cancel-create` \* | no product: visual review |  | `POST …/visual_review/runs/{id}/quarantine_lifts/{request_id}/cancel/` |
| `visual-review-runs-quarantine-lifts-list` \* | no product: visual review |  | `GET …/visual_review/runs/{id}/quarantine_lifts/` |
| `visual-review-runs-recompute-create` \* | no product: visual review |  | `POST …/visual_review/runs/{id}/recompute/` |
| `visual-review-runs-reject-create` | no product: visual review |  | `POST …/visual_review/runs/{id}/reject/` |
| `visual-review-runs-retrieve` \* | no product: visual review |  | `GET …/visual_review/runs/{id}/` |
| `visual-review-runs-snapshot-history-list` \* | no product: visual review |  | `GET …/visual_review/runs/{id}/snapshot-history/` |
| `visual-review-runs-snapshots-list` \* | no product: visual review |  | `GET …/visual_review/runs/{id}/snapshots/` |
| `visual-review-runs-tolerate-create` \* | no product: visual review |  | `POST …/visual_review/runs/{id}/tolerate/` |
| `visual-review-runs-tolerated-hashes-list` \* | no product: visual review |  | `GET …/visual_review/runs/{id}/tolerated-hashes/` |

## warehouse sources

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `data-warehouse-source-connect-link` | no product: the data warehouse and its sources |  | `GET …/external_data_sources/connect_link/` |
| `data-warehouse-source-setup` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/setup/` |
| `data-warehouse-stored-credentials-list` | no product: the data warehouse and its sources |  | `GET …/external_data_sources/stored_credentials/` |
| `external-data-destinations-add-sources` \* | no product: the data warehouse and its sources |  | `POST …/external_data_destinations/{id}/add_sources/` |
| `external-data-destinations-connect-link` \* | no product: the data warehouse and its sources |  | `GET …/external_data_destinations/connect_link/` |
| `external-data-destinations-connect-link-status` \* | no product: the data warehouse and its sources |  | `GET …/external_data_destinations/connect_link_status/` |
| `external-data-destinations-create` \* | no product: the data warehouse and its sources |  | `POST …/external_data_destinations/` |
| `external-data-destinations-delete` \* | no product: the data warehouse and its sources |  | `DELETE …/external_data_destinations/{id}/` |
| `external-data-destinations-delivery-failures` \* | no product: the data warehouse and its sources |  | `GET …/external_data_destinations/{id}/delivery_failures/` |
| `external-data-destinations-list` \* | no product: the data warehouse and its sources |  | `GET …/external_data_destinations/` |
| `external-data-destinations-retrieve` \* | no product: the data warehouse and its sources |  | `GET …/external_data_destinations/{id}/` |
| `external-data-destinations-test-connection` \* | no product: the data warehouse and its sources |  | `POST …/external_data_destinations/{id}/test_connection/` |
| `external-data-destinations-update` \* | no product: the data warehouse and its sources |  | `PATCH …/external_data_destinations/{id}/` |
| `external-data-schemas-cancel` | no product: the data warehouse and its sources |  | `POST …/external_data_schemas/{id}/cancel/` |
| `external-data-schemas-delete-data` | no product: the data warehouse and its sources |  | `DELETE …/external_data_schemas/{id}/delete_data/` |
| `external-data-schemas-delete-history-table` | no product: the data warehouse and its sources |  | `DELETE …/external_data_schemas/{id}/history_table/` |
| `external-data-schemas-destinations-retrieve` \* | no product: the data warehouse and its sources |  | `GET …/external_data_schemas/{id}/destinations/` |
| `external-data-schemas-destinations-update` \* | no product: the data warehouse and its sources |  | `PATCH …/external_data_schemas/{id}/destinations/` |
| `external-data-schemas-incremental-fields-create` | no product: the data warehouse and its sources |  | `POST …/external_data_schemas/{id}/incremental_fields/` |
| `external-data-schemas-list` | no product: the data warehouse and its sources |  | `GET …/external_data_schemas/` |
| `external-data-schemas-partial-update` | no product: the data warehouse and its sources |  | `PATCH …/external_data_schemas/{id}/` |
| `external-data-schemas-reload` | no product: the data warehouse and its sources |  | `POST …/external_data_schemas/{id}/reload/` |
| `external-data-schemas-resync` | no product: the data warehouse and its sources |  | `POST …/external_data_schemas/{id}/resync/` |
| `external-data-schemas-retrieve` | no product: the data warehouse and its sources |  | `GET …/external_data_schemas/{id}/` |
| `external-data-sources-add-table` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/add_table/` |
| `external-data-sources-bulk-update-schemas` | no product: the data warehouse and its sources |  | `PATCH …/external_data_sources/{id}/bulk_update_schemas/` |
| `external-data-sources-cdc-status-retrieve` | no product: the data warehouse and its sources |  | `GET …/external_data_sources/{id}/cdc_status/` |
| `external-data-sources-check-cdc-prerequisites-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/check_cdc_prerequisites/` |
| `external-data-sources-connections-list` | no product: the data warehouse and its sources |  | `GET …/external_data_sources/connections/` |
| `external-data-sources-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/` |
| `external-data-sources-create-webhook-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/create_webhook/` |
| `external-data-sources-delete-webhook-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/delete_webhook/` |
| `external-data-sources-destinations-retrieve` \* | no product: the data warehouse and its sources |  | `GET …/external_data_sources/{id}/destinations/` |
| `external-data-sources-destinations-update` \* | no product: the data warehouse and its sources |  | `PATCH …/external_data_sources/{id}/destinations/` |
| `external-data-sources-destroy` | no product: the data warehouse and its sources |  | `DELETE …/external_data_sources/{id}/` |
| `external-data-sources-disable-cdc-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/disable_cdc/` |
| `external-data-sources-draft-custom-manifest` \* | no product: the data warehouse and its sources |  | `POST …/external_data_sources/draft_custom_manifest/` |
| `external-data-sources-enable-cdc-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/enable_cdc/` |
| `external-data-sources-list` | no product: the data warehouse and its sources |  | `GET …/external_data_sources/` |
| `external-data-sources-partial-update` | no product: the data warehouse and its sources |  | `PATCH …/external_data_sources/{id}/` |
| `external-data-sources-refresh-schemas` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/refresh_schemas/` |
| `external-data-sources-reload` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/reload/` |
| `external-data-sources-repair-cdc-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/repair_cdc/` |
| `external-data-sources-resume-cdc-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/resume_cdc/` |
| `external-data-sources-retrieve` | no product: the data warehouse and its sources |  | `GET …/external_data_sources/{id}/` |
| `external-data-sources-revenue-config-update` | no product: the data warehouse and its sources |  | `PATCH …/external_data_sources/{id}/revenue_analytics_config/` |
| `external-data-sources-update-cdc-settings-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/update_cdc_settings/` |
| `external-data-sources-update-webhook-inputs-create` | no product: the data warehouse and its sources |  | `POST …/external_data_sources/{id}/update_webhook_inputs/` |
| `external-data-sources-webhook-info-retrieve` | no product: the data warehouse and its sources |  | `GET …/external_data_sources/{id}/webhook_info/` |
| `external-data-sources-wizard` | no product: the data warehouse and its sources |  | `GET …/external_data_sources/wizard/` |
| `warehouse-migration-connect-link` \* | no product: the data warehouse and its sources |  | `GET …/warehouse_migrations/connect_link/` |
| `warehouse-migration-get` \* | no product: the data warehouse and its sources |  | `GET …/warehouse_migrations/{id}/` |
| `warehouse-migration-item-apply` \* | no product: the data warehouse and its sources |  | `POST …/external_data_sources/apply_migration_item/` |
| `warehouse-migration-item-skip` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_migrations/{id}/items/{item_id}/skip/` |
| `warehouse-migration-items-list` \* | no product: the data warehouse and its sources |  | `GET …/warehouse_migrations/{id}/items/` |
| `warehouse-migration-items-skip` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_migrations/{id}/items/skip/` |
| `warehouse-migration-refresh` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_migrations/{id}/refresh/` |
| `warehouse-migration-start-upload` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_migrations/upload/` |
| `warehouse-migration-upload-connections` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_migrations/{id}/connections/` |
| `warehouse-migrations-list` \* | no product: the data warehouse and its sources |  | `GET …/warehouse_migrations/` |

## warehouse suggestions

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `warehouse-suggestions-accept-execute` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_suggestions/{id}/accept/` |
| `warehouse-suggestions-accept-prepare` \* | no product: the data warehouse and its sources |  | by its own code |
| `warehouse-suggestions-assign` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_suggestions/{id}/assign/` |
| `warehouse-suggestions-dismiss` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_suggestions/{id}/dismiss/` |
| `warehouse-suggestions-get` \* | no product: the data warehouse and its sources |  | `GET …/warehouse_suggestions/{id}/` |
| `warehouse-suggestions-list` \* | no product: the data warehouse and its sources |  | `GET …/warehouse_suggestions/` |
| `warehouse-suggestions-resume` \* | no product: the data warehouse and its sources |  | `POST …/warehouse_suggestions/{id}/resume/` |
| `warehouse-suggestions-status` \* | no product: the data warehouse and its sources |  | `GET …/warehouse_suggestions/status/` |

## web analytics

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `heatmaps-events` | not here: We have no page of heatmaps |  | `GET …/heatmaps/events/` |
| `heatmaps-list` | not here: We have no page of heatmaps |  | `GET …/heatmaps/` |
| `heatmaps-saved-create` | no product: saved heatmaps |  | `POST …/saved/` |
| `heatmaps-saved-get` | no product: saved heatmaps |  | `GET …/saved/{short_id}/` |
| `heatmaps-saved-list` | no product: saved heatmaps |  | `GET …/saved/` |
| `heatmaps-saved-regenerate` | no product: saved heatmaps |  | `POST …/saved/{short_id}/regenerate/` |
| `heatmaps-saved-update` | no product: saved heatmaps |  | `PATCH …/saved/{short_id}/` |
| `path-cleaning-rules-update` | works |  | by its own code |
| `query-web-overview` | works | yes | `POST …/query/` |
| `query-web-stats` | works | yes | `POST …/query/` |
| `query-web-vitals` | works | yes | `POST …/query/` |
| `web-analytics-bot-rules-create` | not here: The list of bots is part of the server |  | `POST …/web_analytics_bot_rules/` |
| `web-analytics-bot-rules-destroy` | not here: The list of bots is part of the server |  | `DELETE …/web_analytics_bot_rules/{id}/` |
| `web-analytics-bot-rules-list` | not here: The list of bots is part of the server |  | `GET …/web_analytics_bot_rules/` |
| `web-analytics-path-cleaning-suggestions-apply` \* | not here: A model of the server writes the suggestions, and ours calls none; `path-cleaning-rules-update` works |  | `POST …/web_analytics_path_cleaning_suggestions/{id}/apply/` |
| `web-analytics-path-cleaning-suggestions-generate` \* | not here: A model of the server writes the suggestions, and ours calls none; `path-cleaning-rules-update` works |  | `POST …/web_analytics_path_cleaning_suggestions/generate/` |
| `web-analytics-weekly-digest` | fixed | yes | `GET …/web_analytics/weekly_digest/` |

## wizard

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `wizard-install-start` | no product: the set-up wizard |  | `POST …/wizard/installs/` |
| `wizard-install-status` | no product: the set-up wizard |  | `GET …/wizard/installs/{run_id}/` |
| `wizard-run-get` | no product: the set-up wizard |  | `GET …/wizard/runs/{run_id}/` |
| `wizard-run-list` | no product: the set-up wizard |  | `GET …/wizard/runs/` |

## workflows

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `broadcasts-create` | no product: workflows and e-mail campaigns |  | `POST …/hog_flows/` |
| `workflows-archive` | no product: workflows and e-mail campaigns |  | by its own code |
| `workflows-blast-radius` | no product: workflows and e-mail campaigns |  | `POST …/hog_flows/user_blast_radius/` |
| `workflows-convert-to-broadcast` | no product: workflows and e-mail campaigns |  | `POST …/hog_flows/{id}/convert_to_broadcast/` |
| `workflows-create` | no product: workflows and e-mail campaigns |  | `POST …/hog_flows/` |
| `workflows-create-email-template` | no product: workflows and e-mail campaigns |  | `POST …/messaging_templates/` |
| `workflows-data-suggestions-create` | no product: workflows and e-mail campaigns |  | `POST …/workflow_data_suggestions/build/` |
| `workflows-data-suggestions-get` | no product: workflows and e-mail campaigns |  | `GET …/workflow_data_suggestions/current/` |
| `workflows-data-suggestions-list` | no product: workflows and e-mail campaigns |  | `POST …/workflow_data_suggestions/generate/` |
| `workflows-disable` | no product: workflows and e-mail campaigns |  | by its own code |
| `workflows-discard-draft` | no product: workflows and e-mail campaigns |  | `POST …/hog_flows/{id}/discard_draft/` |
| `workflows-email-activity` \* | no product: workflows and e-mail campaigns |  | `GET …/workflow_email_log/{id}/activity/` |
| `workflows-email-drafts-create` \* | no product: workflows and e-mail campaigns |  | `POST …/workflow_data_suggestions/build_for_events/` |
| `workflows-email-get` \* | no product: workflows and e-mail campaigns |  | `GET …/workflow_email_log/{id}/` |
| `workflows-emails-list` \* | no product: workflows and e-mail campaigns |  | `GET …/workflow_email_log/` |
| `workflows-enable` | no product: workflows and e-mail campaigns |  | `PATCH …/hog_flows/{id}/` |
| `workflows-get` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/` |
| `workflows-get-email-template` | no product: workflows and e-mail campaigns |  | `GET …/messaging_templates/{id}/` |
| `workflows-get-invocation` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/invocation_results/{invocation_id}/` |
| `workflows-get-revision` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/revisions/{version}/` |
| `workflows-global-stats` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/metrics/global/` |
| `workflows-import-customerio` | no product: workflows and e-mail campaigns |  | `POST …/workflow_imports/` |
| `workflows-import-notes` | no product: workflows and e-mail campaigns |  | `GET …/workflow_imports/for_workflow/` |
| `workflows-list` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/` |
| `workflows-list-batch-jobs` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/batch_jobs/` |
| `workflows-list-email-templates` | no product: workflows and e-mail campaigns |  | `GET …/messaging_templates/` |
| `workflows-list-invocations` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/invocation_results/` |
| `workflows-list-proposals` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/proposals/` |
| `workflows-list-revisions` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/revisions/` |
| `workflows-list-versions` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/revisions/` |
| `workflows-logs` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/logs/` |
| `workflows-make-email-template-transactional-execute` | no product: workflows and e-mail campaigns |  | `POST …/messaging_templates/{id}/make_transactional/` |
| `workflows-make-email-template-transactional-prepare` | no product: workflows and e-mail campaigns |  | by its own code |
| `workflows-patch-action-email` | no product: workflows and e-mail campaigns |  | `PATCH …/hog_flows/{id}/actions/{action_id}/email/` |
| `workflows-patch-email-template` | no product: workflows and e-mail campaigns |  | `PATCH …/messaging_templates/{id}/design/` |
| `workflows-patch-graph` | no product: workflows and e-mail campaigns |  | `PATCH …/hog_flows/{id}/graph/` |
| `workflows-publish` | no product: workflows and e-mail campaigns |  | `POST …/hog_flows/{id}/publish/` |
| `workflows-reputation-get` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/reputation/` |
| `workflows-restore-revision` | no product: workflows and e-mail campaigns |  | `POST …/hog_flows/{id}/revisions/{version}/restore/` |
| `workflows-run-batch` | no product: workflows and e-mail campaigns |  | by its own code |
| `workflows-schedule-create` | no product: workflows and e-mail campaigns |  | by its own code |
| `workflows-send-email-execute` | no product: workflows and e-mail campaigns |  | `POST …/messaging/send/email/` |
| `workflows-send-email-prepare` | no product: workflows and e-mail campaigns |  | by its own code |
| `workflows-send-email-template-execute` | no product: workflows and e-mail campaigns |  | `POST …/messaging/send/email/` |
| `workflows-send-email-template-prepare` | no product: workflows and e-mail campaigns |  | by its own code |
| `workflows-sending-rules-get` | no product: workflows and e-mail campaigns |  | `GET …/workflow_sending_rules/current/` |
| `workflows-sending-rules-update` | no product: workflows and e-mail campaigns |  | `PATCH …/workflow_sending_rules/current/` |
| `workflows-setup-status` | no product: workflows and e-mail campaigns |  | `GET …/workflow_setup/status/` |
| `workflows-show-email-template` | no product: workflows and e-mail campaigns |  | `GET …/messaging_templates/{id}/` |
| `workflows-stats` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/metrics/` |
| `workflows-suggest` | no product: workflows and e-mail campaigns |  | `POST …/hog_flows/{id}/proposals/` |
| `workflows-test-run` | no product: workflows and e-mail campaigns |  | `POST …/hog_flows/{id}/invocations/` |
| `workflows-transactional-email-activity` | no product: workflows and e-mail campaigns |  | `GET …/transactional_email_log/{id}/activity/` |
| `workflows-transactional-email-get` | no product: workflows and e-mail campaigns |  | `GET …/transactional_email_log/{id}/` |
| `workflows-transactional-email-results` | no product: workflows and e-mail campaigns |  | `GET …/transactional_email_log/results/` |
| `workflows-transactional-email-stats` | no product: workflows and e-mail campaigns |  | `GET …/transactional_email_log/stats/` |
| `workflows-transactional-emails-list` | no product: workflows and e-mail campaigns |  | `GET …/transactional_email_log/` |
| `workflows-update` | no product: workflows and e-mail campaigns |  | `PATCH …/hog_flows/{id}/` |
| `workflows-update-email-template` | no product: workflows and e-mail campaigns |  | `PATCH …/messaging_templates/{id}/` |
| `workflows-update-schedule` | no product: workflows and e-mail campaigns |  | `PATCH …/hog_flows/{id}/schedules/{schedule_id}/` |
| `workflows-version-stats` | no product: workflows and e-mail campaigns |  | `GET …/hog_flows/{id}/metrics/version/` |

## workspace

| Tool | State | In `/mcp` | Asks |
|---|---|---|---|
| `organizations-get` | works |  | by its own code |
| `projects-get` | works | yes | by its own code |
| `switch-organization` | works |  | by its own code |
| `switch-project` | works |  | by its own code |
