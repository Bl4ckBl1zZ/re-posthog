# 6. Query, dashboard, cohort and flag formats

## 6.1 Which form does an insight have?

`posthog_dashboarditem` has `query` (current) and `filters` (legacy). Rules:

1. `query->>'kind'` is set: use `query`, ignore `filters`.
2. Otherwise `filters->>'insight'` is set, or `filters` has `events` or `actions`: legacy, convert it.
3. Otherwise: empty insight. Copy the row and report it.

**The converter is gone at HEAD.** Migration `0545_insight_filters_to_query` once converted all of them, but at HEAD it only logs how many it skipped ("each insight renders blank until someone opens and saves it"), and `filter_to_query` was removed. So these insights may be broken in the source interface too, and the CLI must bring its own converter (6.3).

`query` has wrappers. Unwrap `source` until you reach the real query:

- `InsightVizNode` around a product analytics query.
- `DataVisualizationNode` around a `HogQLQuery`, with `display`, `chartSettings`, `tableSettings`.
- `DataTableNode` around `HogQLQuery`, `EventsQuery`, `ActorsQuery` and others, with `columns`.
- Old SQL insights can hold a bare `HogQLQuery`.

| Kind | v1 |
| --- | --- |
| `TrendsQuery`, `FunnelsQuery`, `RetentionQuery`, `PathsQuery`, `HogQLQuery` | Yes |
| `StickinessQuery`, `LifecycleQuery` | No. Keep the JSON, show "not supported yet", report |
| `EventsQuery`, `ActorsQuery`, `PathsV2Query`, `CalendarHeatmapQuery`, `WebOverviewQuery` and other web, revenue, marketing, experiment, log, trace, metric and error queries | No, same treatment |

Full list: `NodeKind` in `posthog/schema_enums.py`. Never drop an insight for its kind: dashboards point to it.

## 6.2 Versions of query JSON

Each query node has an optional `version`; missing means 1. Latest: `TrendsQuery` 4, `StickinessQuery` 4, `RetentionQuery`, `FunnelsQuery`, `LifecycleQuery` and `CalendarHeatmapQuery` 2 (`frontend/src/queries/schema/latest-versions.json`). PostHog upgrades when it **reads** (`posthog/schema_migrations/`), so the database holds all versions. The CLI must apply the same steps:

| Migration | Applies to | Change |
| --- | --- | --- |
| 0001 | RetentionQuery 1 | `retentionFilter.showMean` (bool or text) becomes `meanRetentionCalculation` (`simple`, `weighted`, `none`) |
| 0002 | TrendsQuery, StickinessQuery 1 | `hiddenLegendIndexes` becomes `resultCustomizations[<index>].hidden = true` |
| 0003 | TrendsQuery, StickinessQuery 2 | Merges customisations that differ only in `compare_label` |
| 0004 | TrendsQuery, StickinessQuery 3; FunnelsQuery, LifecycleQuery, CalendarHeatmapQuery 1 | Adds a missing `kind` to series and funnel exclusions: with `table_name` a data warehouse node, with `nodes` a `GroupNode`, with `id` and no `event` an `ActionsNode`, else `EventsNode` |

Nodes nest (`funnelPathsFilter.funnelSource`, queries in notebooks and dashboard templates), so walk the whole JSON.

Data that validation would refuse exists in the table. Parse leniently, keep unknown keys, and report them.

### Shapes for v1

Common to all: `dateRange` {`date_from`, `date_to`, `explicitDate`}, `properties` (a list, or `{"type":"AND","values":[{"type":"AND"|"OR","values":[...]}]}`), `filterTestAccounts`, `samplingFactor`, `aggregation_group_type_index`, `modifiers`.

- `TrendsQuery`: `series[]` (`EventsNode` {`event`, null means all events}, `ActionsNode` {`id`}, `GroupNode` {`nodes`, `operator`}, `DataWarehouseNode`) with `math`, `math_property`, `math_property_type`, `math_hogql`, `math_group_type_index`, `properties`, `custom_name`; `interval`; `breakdownFilter`; `compareFilter` {`compare`, `compare_to`}; `trendsFilter` {`display`, `formula` or `formulas` or `formulaNodes`, `smoothingIntervals`, ...}; `conversionGoal`.
- `FunnelsQuery`: `series`, `funnelsFilter` {`funnelVizType` steps, time_to_convert, trends, flow; `funnelOrderType` ordered, strict, unordered; `funnelWindowInterval`, `funnelWindowIntervalUnit`; `exclusions[]` with `funnelFromStep`, `funnelToStep`; `breakdownAttributionType`, `breakdownAttributionValue`; `funnelAggregateByHogQL`; `funnelStepReference`; `binCount`}. A series item can have `optionalInFunnel`.
- `RetentionQuery`: `retentionFilter` {`period` Hour, Day, Week, Month; `totalIntervals`; `retentionType`; `targetEntity`, `returningEntity` {`id`, `type` events or actions, `properties`}; `retentionReference`; `cumulative`; `minimumOccurrences`; `retentionCustomBrackets`; `aggregationType`, `aggregationProperty`}.
- `PathsQuery`: `pathsFilter` {`includeEventTypes`, `startPoint`, `endPoint`, `pathGroupings`, `excludeEvents`, `stepLimit`, `edgeLimit`, `minEdgeWeight`, `maxEdgeWeight`, `localPathCleaningFilters`, `pathReplacements`, `pathsHogQLExpression`}, `funnelPathsFilter`.
- `HogQLQuery`: `query`, `values`, `filters`, `variables` {`<uuid>`: {`variableId`, `code_name`, `value`, `isNull`}}, `connectionId` (another database: not supported), `sendRawQuery`. SQL that names tables the target does not have must be reported. Parse each one with the target's parser during `check`.

Math, operator and display values: enums `BaseMathType`, `PropertyMathType`, `CountPerActorMathType`, `FunnelMathType`, `PropertyOperator`, `ChartDisplayType` in `posthog/schema_enums.py`. `check` lists each value in use that the target does not know, with the insights.

## 6.3 Legacy `filters` to `query`

**UNVERIFIED** in this checkout, as the original converter is not in it. The left column is from stored data of earlier releases, the right one is the HEAD schema. `check` proves it on a real install: insights that have both fields were converted by PostHog itself, so convert `filters` with our code and compare with `query`. Every difference is a finding.

| Legacy key | Current |
| --- | --- |
| `insight`: `TRENDS`, `FUNNELS`, `RETENTION`, `PATHS`, `STICKINESS`, `LIFECYCLE` | Kind. Missing means `TRENDS`. `SESSIONS` is long gone: report |
| `events[]`, `actions[]`, `data_warehouse[]`, each with `id`, `name`, `custom_name`, `type`, `order`, `math*`, `properties` | `series`, merged and sorted by `order`. Event `id` null means all events. Action `id` can be a string: make it a number |
| `new_entity` | Drop |
| `date_from`, `date_to`, `explicit_date` | `dateRange`. Missing `date_from` means `-7d`. `all` stays |
| `interval` | `interval`. `minute` was once stored where not allowed: use `hour` |
| `properties` | `properties`, after cleaning (6.4) |
| `filter_test_accounts` (bool or `"true"`) | `filterTestAccounts` |
| `aggregation_group_type_index` | Same. In funnels and retention also `funnel_aggregate_by_hogql` |
| `sampling_factor` | `samplingFactor` |
| `breakdown`, `breakdown_type`, `breakdown_group_type_index`, `breakdowns`, `breakdown_limit`, `breakdown_histogram_bin_count`, `breakdown_normalize_url`, `breakdown_hide_other_aggregation` | `breakdownFilter`, same names. `breakdowns` items used `value` or `property`: rename to `property`. One item in a funnel becomes `breakdown` |
| `compare`, `compare_to` | `compareFilter` |
| `display`, `formula`, `smoothing_intervals`, `show_legend`, `show_values_on_series`, `show_percent_stack_view`, `aggregation_axis_format`, `aggregation_axis_prefix`, `aggregation_axis_postfix`, `decimal_places`, `y_axis_scale_type`, `hidden_legend_keys` | `trendsFilter` in camelCase |
| `shown_as`: `Stickiness`, `Lifecycle` | Older way to say the kind |
| `funnel_viz_type`, `funnel_order_type`, `funnel_window_interval`, `funnel_window_interval_unit`, `funnel_window_days`, `funnel_step_reference`, `funnel_from_step`, `funnel_to_step`, `bin_count` (`auto` means missing), `exclusions`, `breakdown_attribution_type`, `breakdown_attribution_value`, `layout` | `funnelsFilter`. `funnel_window_days: n` becomes interval n, unit `day`. Exclusion items use `funnel_from_step`, `funnel_to_step`. `display: FunnelViz` means steps, `ActionsLineGraph` with no viz type means trends |
| `retention_type`, `retention_reference`, `total_intervals`, `returning_entity`, `target_entity`, `period` | `retentionFilter`. `period` can be lower case. An entity can be JSON in a string. Missing entity means `$pageview` |
| `include_event_types`, `start_point`, `end_point`, `path_groupings`, `exclude_events`, `step_limit`, `edge_limit`, `min_edge_weight`, `max_edge_weight`, `local_path_cleaning_filters`, `path_replacements`, `paths_hogql_expression`, `path_start_key`, `path_end_key`, `path_dropoff_key` | `pathsFilter`. `path_type` is the older single value. `funnel_paths` and `funnel_filter` become `funnelPathsFilter` |

Numbers and booleans can be strings, since these came from URL parameters. Lists can be JSON in a string.

## 6.4 Property filters, old and new

Current: `{"key", "type", "value", "operator", "group_type_index"?}`. Rules in `posthog/hogql_queries/legacy_compatibility/clean_properties.py`:

| Stored | Becomes |
| --- | --- |
| `{"utm_medium__icontains": "email"}` (one key) | `{"key":"utm_medium","operator":"icontains","value":"email","type":"event"}` |
| Same with several keys | The code tests for exactly one key, so it treats more as invalid. Turn each into a filter, and report |
| `type: "events"` | `event` |
| `type` missing | `event`, except in cohorts, where it is `person` |
| `values` with no `value` | `value` |
| `type` `precalculated-cohort`, `static-cohort` | `cohort` |
| `type: "cohort"` with other `key` | `key: "id"`; operator `in`, or `not_in` if `negation` |
| No `operator` | `exact`, except for `hogql` |
| null in a list value | Removed |
| A list | `{"type":"AND","values":[{"type":"AND","values":[...]}]}` |

Types seen in v1: `event`, `person`, `cohort`, `group`, `element`, `session`, `hogql`, `feature`, `event_metadata`, `person_metadata`.

## 6.5 Dashboard filters and variables

`posthog_dashboard.filters`: `date_from`, `date_to`, `explicitDate`, `properties`, `breakdown_filter`, `interval`, `filterTestAccounts` (absent, true or false: three states), `compareFilter`. `posthog_dashboardtile.filters_overrides`: the same plus `ignoreDashboardFilters`.

Order of priority: tile, then dashboard, then the insight (`posthog/hogql_queries/apply_dashboard_filters.py`).

- Single values (interval, breakdown, test accounts): the higher layer replaces.
- Date range is one unit: a layer that sets either end replaces both and `explicitDate`.
- Properties add up with AND, except that a lower filter which contradicts a higher one is dropped.
- `ignoreDashboardFilters: true` on a tile leaves the dashboard layer out.

`posthog_dashboard.variables` is `{"<variable uuid>": {"code_name", "variableId", "value", "isNull"}}` and overrides values in `HogQLQuery.variables`. Definitions are in `posthog_insightvariable`: type `String`, `Number`, `Boolean`, `List`, `Date`, with `default_value` and `values`. In SQL: `{variables.<code_name>}`. Keep the uuids.

## 6.6 Cohorts

**Current:** `filters = {"properties": {"type":"OR","values":[{"type":"AND","values":[<leaf>...]}...]}, "filterTestAccounts"?}`. Groups can nest. Leaves (`posthog/api/cohort.py`):

- `{"type":"person","key","value","operator","negation"}`
- `{"type":"person_metadata",...}`: columns such as `created_at`
- `{"type":"cohort","key":"id","value":<id>,"negation"}`. Detect cycles.
- `{"type":"behavioral","key":<event name or action id>,"event_type":"events"|"actions","value":<kind>,"time_value","time_interval","negation","operator","operator_value","event_filters"[],"explicit_datetime","explicit_datetime_to","seq_event","seq_event_type","seq_time_value","seq_time_interval","total_periods","min_periods"}`. Kinds: `performed_event`, `performed_event_multiple`, `performed_event_first_time`, `performed_event_sequence`, `performed_event_regularly`, `stopped_performing_event`, `restarted_performing_event`.
- Computed keys `bytecode`, `bytecode_error`, `conditionHash`: drop.
- `time_value` can be a string (`"30"`).

**Oldest:** `groups = [{"properties": ..., "action_id", "event_id", "days", "count", "count_operator", "start_date", "end_date", "label"}]`, used only if `filters` is empty. From `Cohort.properties` and `legacy_groups_to_filters` (`products/cohorts/backend/models/cohort.py`, `.../util.py`):

- Groups are joined with OR.
- `properties` as list: type `event` or none becomes `person` (an old bug wrote `event`). As a plain dict `{"key": value}`: each pair becomes a person filter. **Properties win: `action_id` or `event_id` in the same group is ignored.**
- `action_id` or `event_id`: behavioural, `performed_event_multiple` if `count` is above 0, else `performed_event`; interval `day`, value `days` or 365, operator `count_operator`, operator value `count`. `start_date` and `end_date` are not used.
- Person filter without operator: `exact`. Cohort filter with `not_in`: `negation: true`.
- If one group is invalid, PostHog converts none of them. Report that cohort; do not save an empty one, since a flag may use it.

**Query cohorts:** `query` holds a `HogQLQuery` or `ActorsQuery`. Dynamic at the source; supported at the target only if it can run the SQL.

`check` also prints cohorts with `errors_calculating > 0` or an old `last_calculation`: at the source their members are out of date, so counts will differ.

## 6.7 Feature flag `filters`

```json
{"groups": [{"properties": [], "rollout_percentage": 50, "variant": null, "aggregation_group_type_index": null}],
 "multivariate": {"variants": [{"key": "control", "name": "", "rollout_percentage": 50}]},
 "payloads": {"true": "{\"a\": 1}"}, "aggregation_group_type_index": null,
 "holdout": {"id": 42, "exclusion_percentage": 10}, "feature_enrollment": true, "early_exit": false}
```

Source: `rust/feature-flags/src/flags/flag_models.rs`, `products/feature_flags/backend/api/filters_schema.py`.

| Stored | Meaning |
| --- | --- |
| `filters = {}` or no `groups`, with the column `rollout_percentage` | Oldest form: one group with that percentage. **UNVERIFIED** which code still reads the column. `check` lists flags where it is set and `groups` is missing |
| `filters.properties` at the top level | Old form: one group with these properties |
| `rollout_percentage` null in a group | 100 |
| `aggregation_group_type_index` in a group: absent, or null | Different! Absent means use the flag's value. Null means person |
| `payloads` values | JSON as a **string**. Very old ones can be raw JSON. Boolean flags use the key `"true"` |
| `holdout_groups` | Old form of `holdout`: rollout percentage meant the share left out, variant `holdout-<id>` |
| `super_groups` | Old early access: a condition on person property `$feature_enrollment/<key>`. Now `feature_enrollment: true` |
| Property `type: "flag"` | Depends on another flag. `key` is the **flag id** (text or number), operator `flag_evaluates_to`, value `true`, `false` or a variant. Ids must be kept or mapped |
| Property `type: "cohort"` | `value` is the cohort id, operator `in` or `not_in`, or old `negation` |
| Operator `min`, `max` | `gte`, `lte` |
| `version: 2` in `filters` | **A new format**: `return_type`, `default_value`, `rules[]` with `rule_type`, `targeting`, `seed`, `assign_by`, `variants` (`rust/feature-flags/src/flags/config_v2.rs`). Stop on it unless the target has it. The hash uses `seed`, not the key |

**Bucketing must match exactly**, or users change variant at cutover:

```
hash(prefix, id, salt) = first 15 hex digits of SHA1(prefix + id + salt) / 0xfffffffffffffff
rollout: prefix = "<flag key>.", salt = ""        in the group if hash <= rollout_percentage / 100
variant: prefix = "<flag key>.", salt = "variant"  first variant whose summed share is above the hash
holdout: prefix = "holdout-",    salt = ""
```

`id` is the distinct id, or the device id (`bucketing_identifier`), or the group key, or `hash_key` from `posthog_featureflaghashkeyoverride` when `ensure_experience_continuity` is on. The key is part of the hash, so a renamed flag gives other results. Vectors are in the fixtures.

To verify flags: take a sample of persons and evaluate all active flags on both sides with the same input.

## 6.8 Actions

`steps_json`: list of `{"event", "properties", "selector", "tag_name", "text", "text_matching", "href", "href_matching", "url", "url_matching"}`, joined with OR. Matching is `exact`, `contains` or `regex`; missing means `contains` for `url`, `exact` for `text` and `href`. Before 0409: the same fields as columns of `posthog_actionstep`. `selector` works on `elements_chain`. `bytecode` is computed: drop.
