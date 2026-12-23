# Converters for stored PostHog definitions

Pure functions that turn every stored format of insights, dashboard filters, cohorts,
actions and feature flags into the current one, or say why that is not possible.

- Nothing disappears silently: each change, loss and unsupported part has a note.
- Settings of insights that are kept and not drawn are in `looks`. They are listed in
  `web/src/features/insights/lost-looks.json`, which the page of an insight reads too.
  Whoever builds one deletes its line there.
- Notes hold a path and a fixed text, so they can be logged. Words are written out only if
  they are in PostHog's schema, and a key that a customer can choose is `[key 0]`: the
  first key of that object in alphabetical order.
- `Ready` can be calculated. `KeptOnly` must be stored but not calculated, because
  leaving out the unsupported part would give wrong numbers. `Failed` returns the stored
  JSON (null if it is nested deeper than 128 levels, which stored JSON cannot be).
- Store the outcome. A part that could not be read is not in the new value, so
  converting that value again may say `Ready`.

The reference is PostHog at 91bf421c, plus older commits for formats whose code is gone.
Only MIT licensed parts were used, never `ee/`, as a source of behaviour.
`posthog-query-schema.json` is an excerpt of `frontend/src/queries/schema.json`; its
licence is in `LICENSE-posthog`.

## Formats and evidence

### Insights

| Stored | Becomes | Evidence |
| --- | --- | --- |
| `query` with a `kind` | the same, at the latest version | `query` wins over `filters` in PostHog |
| Bare query of an insight | inside `InsightVizNode` | migration 0545 (642cc55e04) |
| Query of an older version | version 4 (trends, stickiness) or 2 (funnels, retention, lifecycle) | `schema_migrations` 0001 to 0004 |
| `DataTableNode` with `PersonsNode` | `ActorsQuery` | migration 0459 |
| `filters` of trends, funnels, retention, paths, stickiness, lifecycle | the query of that kind | `filter_to_query.py` at 454531509c, `filtersToQueryNode.ts` at 2faaeca749 |
| `insight` missing, or in lower case | trends, or the kind in capitals | `InsightMixin` |
| `shown_as: Stickiness`, next to any `insight` | `StickinessQuery` | `_insight_type` in `filter_to_query.py` |
| `shown_as: Lifecycle` with `insight: TRENDS` | `LifecycleQuery` | migration 0149 |
| Event with an empty text as id | an event that matches nothing | `_get_event_expr` in `trends_query_builder.py` |
| `insight: SESSIONS` | trends, lossy | `filter_to_query.py` |
| `properties` as map, list, group, nested groups | group of groups; a plain list for one event | `clean_properties.py`, `mixins/property.py` |
| Lists and objects as JSON in a string | the list or object | `mixins` read URL parameters |
| Several `breakdowns` with `value` | with `property` | 1a3a550cf5 |
| `breakdown_type` `undefined` or `events` | none, or `event` | `filter_to_query.py`, `filtersToQueryNode.ts` |
| `funnel_window_days` | window of that many days | `FunnelWindowDaysMixin` |
| Funnel with `display: ActionsLineGraph` | funnel trend | `FunnelTypeMixin` |
| Retention `period` as one letter | whole word | migration 0109 |
| Entity with `properties` in retention | without them | `EntitiesDerivedMixin` never read them |
| `path_type` | `includeEventTypes` | `PathTypeMixin` |
| `hidden_legend_keys` | hidden results or breakdowns | `filtersToQueryNode.ts` |
| `math` of a property without `math_property`, `unique_group` without an index, `hogql` without SQL, in both forms | the plain count of events, lossy | `select_aggregation` in `trends/aggregation_operations.py` |
| Unknown key inside a source query | kept only, unless it is only a look; the names from before 2024 too | `extra="forbid"` in `posthog/schema.py`; PostHog upgrades only `showMean` and `hiddenLegendIndexes` |
| Data warehouse series, another database, raw SQL | kept only | v1 has none of these |
| Stickiness, lifecycle | mapped | |
| Every other kind, or an unknown one | kept only | |

### Dashboards and tiles

| Stored | Becomes | Evidence |
| --- | --- | --- |
| `properties` as map, list, AND groups | plain list | `apply_dashboard_filters.py`, `test_merge_filters_by_priority.py` |
| `properties` with a real OR | kept only | a dashboard joins its list with AND |
| `filterTestAccounts` missing, false, true | the same three states | `apply_dashboard_filters.py` |
| `ignoreDashboardFilters` | kept on a tile, left out on a dashboard | `TileFilters` in the schema |

### Cohorts

| Stored | Becomes | Evidence |
| --- | --- | --- |
| `filters` | the same, without calculated fields | `validate_filters` in `posthog/api/cohort.py` |
| Only `groups`, with properties | OR of AND groups on persons, and `from_legacy_groups` | `Cohort.properties`, `legacy_groups_to_filters` |
| Only `groups`, with an event or action | behavioural condition, 365 days if `days` is missing, and `from_legacy_groups` | the same |
| `performed_event_multiple_times` | `performed_event_multiple` | `BEHAVIORAL_VALUE_ALIASES` |
| A cohort id as text, no operator on a person property | a number, `exact` | both readers below |
| Conditions only real-time cohorts have, unknown ones | kept only | `VALIDATE_BEHAVIORAL_PROP_TYPES` |
| `query` with SQL | the same | |
| Static cohort | `filters` and `query` as stored, always ready, never marked | `get_static_cohort_condition`, `prepare_flag_evaluation_state` |

Old `groups` are read as PostHog does it: `count` is cut to a whole number, and text such
as `3x` means no count. An id, a period or an operator that PostHog refuses fails.

If one old group cannot be converted, the whole cohort fails: without it, it would hold
the wrong people. For the same reason one unreadable condition in `filters` makes the
whole cohort kept only. PostHog's insights drop such a condition (`parse_properties`) and
calculate the cohort without it.

**`"from_legacy_groups": true`** stands next to `properties` when only `groups` was
stored. PostHog's insights read `groups`, its flags server does not and sees nobody in
such a cohort. So insights ignore the marker, and the flags crate treats the cohort as
one without members until someone edits it and the marker goes away. If `filters` was
`{}` and not null, a flag on the cohort fails in PostHog; here it also sees nobody.

The marker counts for `/flags` only. `GET /flags/definitions` sends `Cohort.properties`
(`_serialize_legacy_cohort` in `local_evaluation.py`), which does read `groups`, so SDKs
that evaluate locally see the real conditions. That endpoint must ignore the marker and
send `filters.properties`, which holds them. `not_in` was sent as stored and is now
`negation`, which SDKs read the same way inside a cohort. The exception is a condition
that had both: the Python SDK cancels them out, so it saw the people in that cohort, and
now sees those who are not in it, as insights do.

PostHog has two readers for `filters`: insights (`posthog/models/property/parse.py`,
`posthog/hogql_queries/hogql_cohort_query.py`) and the flags server
(`rust/feature-flags/src/cohorts`). Where they differ the stored form stays, with a note.
Our readers must differ in the same way:

| Stored | Insights | Flags |
| --- | --- | --- |
| `not_in` with `negation: true` on a `cohort` condition | either one negates (`expand_cohort_property`), so not in the cohort | cancels out, so in the cohort |
| Cohort condition with another operator, such as `exact` | `operator` is ignored | never matches, and `negation` reverses that |
| `static-cohort`, `dynamic-cohort`, `precalculated-cohort` | like `cohort`, but `not_in` is ignored and only `negation` counts | nobody |
| Cohort id as `5.0` or `" 5 "` | 5 | the flag fails |
| `negation` as text or number | read as a boolean | the flag fails |
| `icontains`, `gt` and others with a list | any entry | the list as one text |
| `in` or `not_in` on a person property | like `exact` and `is_not` | never matches |
| An operator that only insights know | works | the flag fails |
| `properties` as a list | all of it | the flag fails |
| Group type in small letters | like capitals | unknown, so usually the flag fails |
| Group type `property`; groups next to conditions | an error, so kept only | works |
| Only negated conditions, or OR with a negated one, up to the top | an error, so kept only | works |
| An inner group without conditions | an error, so kept only | AND is everyone, OR is nobody |

The outcome is about insights. Flags read `filters` themselves, so store them also when
the outcome is `KeptOnly` or `Failed`.

### Actions

| Stored | Becomes | Evidence |
| --- | --- | --- |
| Rows of `posthog_actionstep` | `steps_json` | migrations 0409 and 0410 |
| Empty text | left out | migration 0168 |
| Missing or unknown `*_matching` | `contains` for the URL, else `exact` | `steps_to_expr` |

### Feature flags

A flag gives the answer that PostHog's server gives today for the stored row. The server
reads `filters` as stored, with the types in `rust/feature-flags/src/flags/flag_models.rs`
and `properties/property_models.rs`. So the converter repairs nothing.

| Stored | Today in PostHog, and here | Becomes |
| --- | --- | --- |
| No `groups`, but the column `rollout_percentage`, or that or `properties` at the root | off | no groups; the note says what was held |
| The same next to `groups` | `groups` decides | left out, lossy |
| `super_groups`, `holdout_groups` | ignored | left out, lossy |
| The same in a source from before the migration that rewrites them (1078, 1051) | read, and rewritten by the next update | `feature_enrollment`, `holdout` |
| `negation` on a filter | ignored | left out, lossy if it was true |
| `in` or `not_in` on a person or group, another operator than these on a cohort, another than `flag_evaluates_to` on a flag | never matches | the same, with a note |
| A percentage below 0 or above 100 | read as it is | the same, with a note |
| Payloads that are not text, or not valid JSON | sent as stored | the same, with a note |
| `min`, `max`, a number as `key`, a cohort id as text | like `gte`, `lte`, text, a number | that |
| Empty `variants` | a flag without variants | `multivariate: null` |
| `aggregation_group_type_index` missing or null in a group | these differ | the same |
| Wrong type, unknown operator or type, missing `type`, `groups: null`, `multivariate: {}`, JSON in a string | cannot be read; the flag is in no answer | kept only, or failed if it is no object |
| `version` other than 1 | another format | kept only |

`KeptOnly` and `Failed` flags must be left out of answers, not answered with false: SDKs
treat the two differently. PostHog then also sets `errorsWhileComputingFlags: true`
(`into_wrapper` in `feature_flag_list.rs`), so that SDKs keep the last value they had. The
recorded case `operator-unknown` has false there; it did not go through that cache.
PostHog itself can evaluate version 2, we cannot.

## Mappings without proof

Our own reading. Nothing in PostHog shows that these are right, or PostHog did
something else and we chose not to follow it.

Where nothing in PostHog shows the answer:

1. One filter stored without a list around it is read as a list of one.
2. Snake case names in dashboard filters (`filter_test_accounts`) mean the current ones.

Where PostHog did something else:

3. `my__key` in an old map: PostHog cuts at the first `__`. We cut at the last, and only
   if an operator follows.
4. An old map with several keys: `mixins` read all, `clean_properties` only one. We read
   all.
5. In an insight, a cohort filter with the operator `exact` becomes `in`, and `negation`
   counts next to `in` and `exact`. `clean_properties` lost the negation, so the numbers
   change, and the note is lossy.
6. `funnel_window_days` is converted. PostHog's converter lost it.
7. Filters of funnel exclusions are kept.
8. A group filter without a group type blocks an insight, since the type cannot be known.

A field that changes the numbers and cannot be read makes an insight `KeptOnly`. Left out
with a lossy note are only looks, and what PostHog's converter leaves out as well: an
unknown `display`, a `sampling_factor` that is no number, breakdowns of legacy retention
insights, `include_custom_events`, events filled in with a template variable such as
`{SIGNED_UP}`, and actions without an id.

## Tests

`crates/migrate/tests/convert`:

- `tables.rs`: a table for each kind of object and each generation.
- `oracle.rs`: 193 pairs of stored and converted JSON, recorded by running PostHog's own
  MIT licensed tests: 83 from `filter_to_query`, 32 from `filtersToQueryNode`, 68 from
  `schema_migrations`, 10 from `clean_properties`. `DIFFERENT` lists where we deviate.
  Seven cohort cases from `TestLegacyGroupsToFilters` and two dashboard cases from
  `test_merge_filters_by_priority.py` are in `tables.rs`.
- `flags.rs`: reads each flag before and after with the server's types and compares; a
  table with today's answer for every form; and all flags in `fixtures/sdk/flags`, on which
  PostHog's own server was run.
- `random.rs`: random input never panics, a second conversion changes nothing, unknown
  keys always give a note, no known key disappears silently, and what is `Ready` without
  unsupported notes fits the schema.
- `strict.rs`: what must not become `Ready`, and that no note holds a stored word: each
  text and each key of a sample of every format is replaced in turn.
- `schema.rs`: a second, stricter reader of the schema excerpt, independent of `nodes.rs`.
