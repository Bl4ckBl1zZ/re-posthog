# Feature flags

Source: `rust/feature-flags/src/`, mainly `api/{types,errors,endpoint}.rs`, `flags/{flag_matching,flag_matching_utils,
flag_match_reason,flag_request}.rs`, `properties/property_matching.rs`, `cohorts/cohort_operations.rs`, and
`products/feature_flags/backend/local_evaluation.py`. Everything here was checked by running PostHog's own flags server
against a database: 493 cases in `fixtures/sdk/flags/` and 129 requests in `fixtures/sdk/http/`. What was only read says so.

## `POST /flags/`

Alias `/decide/`. Trailing slash optional. Limits: 2 MiB on the wire, 4 MiB decompressed, else 413.

| Method | Response |
|---|---|
| POST | Evaluates |
| GET | 200, minimal config with no flags |
| HEAD | 200, empty |
| OPTIONS | 200, empty, preflight or not: the CORS layer answers all of them. The 204 in the handler is never reached |
| Other | 405 |

CORS: GET, POST, OPTIONS, HEAD, echoed origin and headers, credentials allowed, exposes `x-posthog-rate-limit-warning`.

### Body

`Content-Type` `application/json`, `text/plain` or absent: JSON, with `NaN` and `Infinity` tolerated. Another type: 400. gzip by
`Content-Encoding`, by `compression=gzip` or `gzip-js`, or by magic bytes. If JSON fails, base64 is tried.
`application/x-www-form-urlencoded`: field `data` holds base64 JSON.

| Field | Notes |
|---|---|
| `token`, `$token`, `api_key` | Required. Unknown project: 401, unlike capture |
| `distinct_id`, `$distinct_id` | String or number, cut to 200 characters. Missing, null or an object: 400. An empty string is accepted. Not needed with `disable_flags` |
| `$anon_distinct_id` | For experience continuity |
| `$device_id` | For device bucketing |
| `person_properties`, `$properties` | Override stored values for this request, also with null |
| `groups`, `$groups` | `{type: key}`; key is a string or number. An empty string is no group |
| `group_properties`, `$group_properties` | `{type: {name: value}}`. The server sets `$group_key` in each to the key from `groups` |
| `flag_keys`, `flag_keys_to_evaluate` | Only these flags and what they depend on |
| `disable_flags` | true: config only |
| `geoip_disable` | true: do not add `$geoip_*` from the IP. A `$geoip_*` value in the request wins |
| `evaluation_contexts`, `evaluation_environments` | Only flags with one of these tags, or no tag. Empty or absent: all flags |
| `evaluation_runtime` | `client`, `server`; anything else means all. See [Runtime](#runtime) |
| `person_property_keys_known_absent`, `group_property_keys_known_absent` | Treat as absent even if stored. New |
| `timezone`, `sent_at`, `ip_address` | Optional |

### Runtime

A flag can be limited to `client` or `server`; with `all` or no value it is never left out. The runtime of a request is the
first that applies:

1. `evaluation_runtime` in the body. Any value other than `client` and `server` returns every flag.
2. `User-Agent`. When it starts with `posthog-<name>/<version>`: `client` for js, android, ios, react-native, flutter, kmp,
   unity, godot, unreal and electron; `server` for python, ruby, rails, php, laravel, java, go, node, edge, convex, dotnet,
   aspnetcore, elixir, rs, server and the `-mcp` names (`utils/user_agent.rs`). Another `posthog-` name is unknown.
   Otherwise `Mozilla/`, `Chrome/`, `Safari/`, `Firefox/` or `Edge/` anywhere: `client`; `python-requests/` or `curl/`:
   `server`.
3. `Origin`, `Referer`, `Sec-Fetch-Mode` or `Sec-Fetch-Site` present: `client`. `fetch` in Node sends `Sec-Fetch-Mode`, so
   posthog-js-lite on a server counts as a client.
4. Otherwise unknown, and flags for **either** runtime are left out.

Source: `handler/flags.rs`. Cases: `flags/evaluate/runtime-*`, `tags-*`.

### Which response shape

| Request | Shape |
|---|---|
| `v` and `config` both absent | As `v=2&config=true` |
| `v=1` | Legacy |
| `v=2`, `v=3`, `v` above 4 | V2 |
| `v=4` | V4 where the server has it enabled, else V2. **posthog-js, node and python ask for `v=4` and accept V2** |

`/decide/` behaves the same unless PostHog's proxy adds `X-Original-Endpoint: decide`. SDKs that call `/decide/`
expect the old shapes, so build that on the path:

| `/decide/` | Shape |
|---|---|
| `v` absent or 1 | `featureFlags` is an **array** of enabled keys |
| `v=2` | `featureFlags` is a map of enabled flags only |
| `v=3` | Legacy |
| `v=4` | V2 |

`/decide/` includes the config unless `config=false`; `/flags/` only with `config=true`. The config keys are those of
[config-and-assets.md](config-and-assets.md), at the top level.

**V2**, enough for every current SDK:

```json
{
  "errorsWhileComputingFlags": false,
  "flags": {
    "beta": {
      "key": "beta", "enabled": true, "variant": "test",
      "reason": {"code": "condition_match", "condition_index": 0, "description": "Matched condition set 1"},
      "metadata": {"id": 1, "version": 3, "description": null, "payload": "{\"a\":1}", "has_experiment": false}
    }
  },
  "requestId": "0197…", "evaluatedAt": 1751367600000
}
```

**Legacy:** `featureFlags: {key: true, false or variant}` with false values included, and `featureFlagPayloads: {key:
payload}`, instead of `flags`.

**V4:** each flag is `{key, value, reason, metadata}` where `value` is true, false or the variant, and metadata also has
`config_version` and `variant_key`.

- `metadata.payload` is the stored JSON **as a string**, for example `"{\"a\":1}"`. SDKs parse it. Null without payload.
- A disabled or deleted flag is left out completely, not sent as false. The same goes for flags of another runtime or tag.
- The order of flags has no meaning.
- A flag that could not be computed has `"failed": true`, `enabled: false` and an error code as reason, and
  `errorsWhileComputingFlags` is true. SDKs then keep their previous value for it. With
  `errorsWhileComputingFlags: false`, posthog-js **replaces** its stored flags, so a wrongly missing flag turns off.
- `minimalFlagCalledEvents: true` lets SDKs send smaller `$feature_flag_called` events. Omit it.

### Errors

| Status | Body |
|---|---|
| 200 | `{"errorsWhileComputingFlags": false, "flags": {}, "quotaLimited": ["feature_flags"], …}` when over quota |
| 400 text | `The distinct_id field is missing from the request. Please include a valid identifier.` |
| 400 text | `Failed to decode request: invalid JSON. Please check your request format and try again.` |
| 401 JSON | `{"type":"authentication_error","code":"not_authenticated","detail":"No API token provided. Please include a valid API token in your request.","attr":null}` |
| 401 JSON | `code: "authentication_failed"`, `detail: "The provided API key is invalid or has expired. Please check your API key and try again."` |
| 413 text | `Decompressed request body exceeded <n> bytes (got <m>). …` |
| 429 JSON | `{"type":"validation_error","code":"rate_limit_exceeded","detail":"Rate limit exceeded","attr":null}` |
| 500, 503, 504 text | Explanations. 504 `Evaluation pool busy, timed out after <n>ms. Please retry.` only when that limit is configured (read, not run) |

## Hashing

```
hash(prefix, identifier, salt) = int(sha1(prefix + identifier + salt).hexdigest()[:15], 16) / 0xfffffffffffffff
```

| Use | prefix | salt | Passes when |
|---|---|---|---|
| Rollout | `"<flag key>."` | `""` | percentage is 100, or `hash <= percentage / 100` |
| Variant | `"<flag key>."` | `"variant"` | first variant whose running total `/ 100` is **greater than** `hash` |
| Holdout | `"holdout-"` | `""` | `hash <= exclusion_percentage / 100` |

- An empty `distinct_id` scores exactly 0 for rollout and variant instead of its real hash, so it passes even a 0 % rollout
  and gets the first variant. posthog-python hashes the empty text instead. **For a holdout the empty id gets its real
  hash**, `hash("holdout-", "")` = 0.9268829483920294.
- Variants that add up to less than 100 leave some users without one: the flag is enabled and `variant` is null.
- A missing `rollout_percentage` means 100.
- Vectors, prefix `holdout-`, no salt: `some_distinct_id` 0.7270002403585725, `test-identifier` 0.4493881716040236,
  `example_id` 0.9402003475831224, `example_id2` 0.6292740389966519.

### Identifier

| Case | Identifier |
|---|---|
| Person flag | Stored continuity key if any, else `$anon_distinct_id` when continuity is on, else `distinct_id` |
| Group flag, or a condition with `aggregation_group_type_index` | Group key. A number is turned to text. No key, null, `""` or another type: false, `no_group_type` |
| `bucketing_identifier: "device_id"` | `$device_id`. Absent: only a condition that needs no hash can match: 100 %, and no variants, a pinned variant, or one variant that covers 100 % |
| Holdout | As above, but the **stored** continuity key is ignored; `$anon_distinct_id` of the request counts |

Experience continuity (`ensure_experience_continuity`): when a request carries `$anon_distinct_id`, the server stores
for this person and flag the id used before login, and keeps using it, so the value does not change at login. Not for
group or device flags.

`person_properties.distinct_id` never changes the identifier; it only wins in conditions on the property `distinct_id`.

## Matching order

1. Inactive or deleted: not in the response.
2. Early access: `feature_enrollment` on, and the person has `$feature_enrollment/<key>`. The answer is that value,
   true when it is `true` or `"true"`. Reason `super_condition_value`.
3. Holdout. If held out: enabled, variant `holdout-<id>`. Reason `holdout_condition_value`.
4. Conditions (`filters.groups`) in order. The first one whose properties all match and whose rollout passes wins.
   Its `variant` override is used if it names an existing variant, else the variant is hashed.
   With `early_exit`, a condition that matches but fails its rollout stops the search.
5. No match: false, with the most informative reason. No condition sets at all: false, `no_group_type`.

`holdout_groups` is an old key and is ignored; only `holdout` counts.

| `reason.code` | `description` | Priority |
|---|---|---|
| `super_condition_value` | | 6 |
| `holdout_condition_value` | | 5 |
| `condition_match` | `Matched condition set <n>`, n from 1 | 4 |
| `out_of_rollout_bound` | `Out of rollout bound` | 3 |
| `no_condition_match` | `No matching condition set` | 2 |
| `no_group_type` | Needed group not in the request | 1 |
| `flag_disabled`, `missing_dependency` | | 0, -1 |

`condition_index` counts from 0. For equal priority the later condition is reported.

Properties used: the stored person, overlaid by `person_properties`, then `distinct_id` added unless
`person_properties` has one, `$os` and `$os_name` copied to each other, and missing `$initial_*` filled from the current value.

A flag can depend on another: a property with `type: "flag"`, `key` the flag **id**, operator `flag_evaluates_to`, and
value `true`, `false` or a variant. `true` matches any enabled value. With `flag_keys`, the dependencies are in the response
too. Flags are computed in dependency order.

| The flag it depends on | Result |
|---|---|
| Exists but is left out of this request: disabled, another runtime, another tag | **Counts as false.** A condition that asks for `false` matches |
| Does not exist, or is deleted | false, `missing_dependency`, even when it asks for `false` and even when another condition would match. **The same for every flag that depends on this one**, at any depth |
| Is the flag itself, or part of a cycle | The flags in the cycle **and all flags that depend on them** are left out of the response, and `errorsWhileComputingFlags` is true |

Cases: `flags/evaluate/dependency-*`. Source: `flags/cache_builder.rs`, `flags/flag_matching.rs`.

## Property operators

| Operator | Behaviour |
|---|---|
| `exact` (default), `is_not` | Whole text, ignoring case, also for `É`/`é`. No trimming. The filter value may be an array: any. Values become their JSON text: `5` equals `"5"` but not `5.0` or `"5.0"`, and null equals `"null"`. An array property never matches one of its elements. **Boolean-like filter values are different, see below** |
| `is_set`, `is_not_set` | By key. A null value counts as set, unless the project has `null_counts_as_not_set` |
| `icontains`, `starts_with`, `ends_with` and their `not_` forms; `icontains_multi`, `not_icontains_multi` with an array | Text, ignoring case for **ASCII only**: `É` does not match `é`. Any value is searched as its JSON text, null as `null`: `icontains "ul"` matches a stored null |
| `regex`, `not_regex` | Search, not full match, case-sensitive. Look-around and back-references work, so use an engine with a backtracking limit. An invalid pattern gives false for **both** |
| `gt`, `gte` (`min`), `lt`, `lte` (`max`) | Numbers or numeric text, also `"1e3"`. Anything else, on either side, does not match |
| `between`, `not_between` | `[low, high]`, both included. `not_between` matches text that is no number. A malformed or reversed range matches nothing |
| `is_date_exact`, `is_date_before`, `is_date_after` | ISO dates, timestamps, or relative such as `-7d` (`h d w m y`, below 10000, else no match). A date or time without a zone is in the project timezone. Numbers are epoch **seconds**; milliseconds give a wrong result. `is_date_exact` compares the instant, not the day |
| `semver_eq` and the other `semver_*` | `v` prefix, leading zeros and missing parts (`1.2` is `1.2.0`) tolerated. `1.2.3-beta` is below `1.2.3`, and `1.2.3+build` is not equal to it. Four parts or other text match nothing, **not even `semver_neq`**. The ranges `semver_tilde`, `semver_caret` and `semver_wildcard` skip pre-releases: `~1.2.3` does not match `1.2.4-beta`. Only when the filter itself is a pre-release (`~1.2.3-alpha`) do later pre-releases of the same version (`1.2.3-beta`) match. `semver_gt` and `semver_lt` do not skip them |
| `in`, `not_in` | Cohorts only |
| `flag_evaluates_to` | Flag dependencies only |

### Boolean-like filter values

When the filter value of `exact` or `is_not` is a boolean, `"true"` or `"false"` in any case, or an array of only such values
(**also an empty array**), PostHog does not compare text. It compares whether filter and property are *true*:

- True: `true`, `"true"` in any case, and arrays whose elements are all true, **including `[]`**.
- Everything else is not true: `false`, `"free"`, `0`, `1`, `"1"`, `""`, null, `{}`, `["x"]`.

| Filter | Matches |
|---|---|
| `exact false`, `exact ["true","false"]` | `false`, `"false"`, `"free"`, `0`, `1`, `""`, null, `{}`, `["x"]`; not a missing property |
| `exact true`, `exact []` | `true`, `"TRUE"`, `[]`, `["true"]`; not `1` or `"1"` |
| `is_not` | The reverse, and it also matches a missing property |

An array such as `[true, "pro"]` is compared as text again. `property_matching_version: 2` turns the rule off. Source:
`is_truthy_or_falsy_property_value` in `properties/property_matching.rs`. Cases: `flags/match/exact-false-*` and the like.

### Missing properties and unknown operators

A **missing** property does not match, except for the `not_` operators, `is_not` and `is_not_set`, which do. `semver_neq` does
not. An operator the server does not know makes the flag unreadable; it is not treated as `exact`.

### Flags that cannot be read

| Stored `filters` of an enabled flag | Response | Flags that depend on it |
|---|---|---|
| Version 1 (or none) with a wrong type, a missing field or an unknown operator, also `groups: null`, a number out of range or nesting that serde cannot hold | Left out, and **`errorsWhileComputingFlags` is true**, so SDKs keep their last value | false, `missing_dependency` |
| Version 2: PostHog evaluates it, this server does not yet | Left out, and **`errorsWhileComputingFlags` is true** | Left out too, so SDKs keep their last value |
| No object, a version other than 1 and 2, or conditions that are no lists of objects (`groups: "x"`, `groups: [null]`, `properties: {…}`) | Left out, without an error | Left out too, without an error |

Source: `flags/feature_flag_list.rs:159`, `handler/flags.rs:475`, `python_reads_conditions` in `flags/config_format.rs`, and
`_omit_unsupported_flags` in `flags_cache.py`.

A disabled flag of version 1 is false whatever its filters are, and flags that depend on it are evaluated. A disabled one of
another version is left out without an error, with its dependents. A cohort that serde cannot hold makes the flags that use
it, also through another cohort, fail as a whole (`internal_error`), whatever their other conditions say. In PostHog all flags
that need stored data then fail with them, and `/flags/definitions` answers 503 for the whole environment; here the others go on,
and `/flags/definitions` leaves out the flags that use it. A cohort whose filters are null has no members. `hasFeatureFlags` counts all enabled flags, also those that cannot
be read (`products/feature_flags/backend/facade/flags.py:32`).

### Differences of this server

- A pattern gets 10,000 backtracking steps, as in PostHog, on texts up to 16 KB, and fewer on longer ones:
  625 up to 256 KB, and 39 above that. Patterns without look-around, back-references, word boundaries and the like need none.
- The compiled patterns of one flag may take about 64 MB, those of a team 128 MB. A flag above that has `"failed": true` with
  `flag_data_parsing_error`. The API refuses more than 32 MB of new patterns in a flag, and what no longer fits for the team.
  A pattern with a part above 10 MB, such as `\w{250}`, is invalid in PostHog and here, and matches nothing. The versions of
  `fancy-regex`, `regex-automata` and `regex-syntax` are those of PostHog, since they decide this.
- If the server knows of a change that it cannot read from the database within 2 seconds, it answers 503. Otherwise it goes
  on with the definitions it knows, and logs their age once a minute.
- The API refuses a list as the value of `regex`, `not_regex`, `icontains` and the like. Stored flags that have one are
  evaluated as in PostHog: the list is one text.

`negation: true` counts **only inside a cohort definition**. On a filter of the flag itself, person or cohort, it is ignored.

## Cohorts

`type: "cohort"`, value the cohort id, operator `in` (also when absent) or `not_in`. A dynamic cohort is a tree
`{"type": "AND" or "OR", "values": [...]}` of person properties and other cohorts, evaluated on the same merged
properties. Static cohorts are a membership table. Behavioural cohorts must be computed ahead of time.
A cohort that does not exist makes the flag fail: `"failed": true`, reason `dependency_not_found_cohort`.

## `GET /flags/definitions`

Alias `/api/feature_flag/local_evaluation`. Query: `token`, `send_cohorts`, `v`. Ignore `send_cohorts` and `v`; the
response always contains cohorts, and `v=2` may add flags in a newer format that you do not have.

- `Authorization: Bearer <phs_ secret key>`; `token` optional. Or a `phx_` personal key; `token` then required.
- HEAD 200, OPTIONS 200, other methods 405.
- `ETag` (weak) and `Cache-Control: private, must-revalidate`. `If-None-Match` equal: 304 with the same headers.
  **Support this**: SDKs poll every 30 s.

```json
{
  "flags": [{
    "id": 1, "team_id": 1, "name": "", "key": "beta", "active": true, "deleted": false,
    "ensure_experience_continuity": false, "version": 3, "evaluation_runtime": "all",
    "bucketing_identifier": null, "evaluation_contexts": [], "has_experiment": false,
    "filters": {
      "groups": [{"properties": [], "rollout_percentage": 50, "variant": null}],
      "multivariate": {"variants": [{"key": "control", "rollout_percentage": 50}, {"key": "test", "rollout_percentage": 50}]},
      "payloads": {"test": "{\"a\":1}"}, "aggregation_group_type_index": null
    }
  }],
  "group_type_mapping": {"0": "organization"},
  "cohorts": {"7": {"type": "AND", "values": [{"key": "plan", "value": "pro", "type": "person", "operator": "exact"}]}},
  "minimal_flag_called_events": false, "property_matching_version": 1, "null_counts_as_not_set": false,
  "timezone": "UTC"
}
```

- **Send inactive flags too**, with `active: false`; SDKs then answer false without a request.
- Static and behavioural cohorts are left out. SDKs treat such flags as undecidable and call `/flags/`.
- For flag dependencies, `key` is rewritten from id to flag key, and `dependency_chain` lists the keys to evaluate, in
  order. Empty when it cannot be resolved.
- `payloads` values are JSON text. For a boolean flag the payload key is `"true"`.
- Keep `property_matching_version` at 1.

| Status | Body |
|---|---|
| 400 text | Any key other than `phs_` without `token`: `The 'token' query parameter is required unless authenticating with a phs_-prefixed token.` |
| 401 | `code` `not_authenticated` (`Authentication credentials were not provided.`) or `authentication_failed` |
| 402 | `{"type":"quota_limited","code":"payment_required","detail":"You have exceeded your feature flag request quota","attr":null}` |
| 403 | `permission_denied` |
| 503 text | Definitions not ready: `A service dependency is temporarily unavailable. …` |

## `GET /api/projects/@current/feature_flags/<key>/remote_config`

Query `token`. Same auth. 200 with the flag's payload: it is JSON text **encoded as a JSON string**, so
`{"a":1}` is sent as `"{\"a\":1}"`. Empty body when there is none, `null` when inactive. `ETag`, `Vary: Authorization`,
`Cache-Control: private, no-cache`. The flag can be named by key or id.

| Status | When | Body |
|---|---|---|
| 401 | No key, or an unknown key | JSON as above |
| 401 | `token` of no project | **Empty** |
| 403 | A key of another project | **Empty** |
| 404 | No such flag, or not a remote config flag | **Empty** |
| 405 | Other than GET, HEAD, OPTIONS | Empty |

## Differences between server and SDK evaluation

SDKs evaluate locally with the same hash. They leave to `/flags/` anything they cannot decide: a property they were not
given, static cohorts, and experience continuity. When a flag gives different answers locally and remotely, the first
thing to compare is the identifier, then the exact property text.

posthog-python 8.20.1 was run on all these cases (`fixtures/sdk/tools/compare_sdk.py`). It agrees on every rollout, variant,
group and cohort it decides, and on boolean-like filter values. It differs on:

- semver pre-release and build suffixes, which it ignores, also in ranges;
- `exact` null; dates in a project timezone other than UTC unless the definitions carry `timezone`;
- an empty distinct id: always its real hash;
- dependencies on a flag that this request leaves out (another runtime or tag): it evaluates the flag. A missing dependency
  is undecided for it, and another condition of the flag may match;
- `$group_key` sent in `group_properties`, which it keeps;
- `is_set` on null when the project has `null_counts_as_not_set`, a setting that neither posthog-python nor posthog-node
  reads. Leave that setting off.
