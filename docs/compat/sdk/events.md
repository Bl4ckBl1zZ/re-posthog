# Events with server-side meaning

What ingestion does after capture has accepted an event. Source: `nodejs/src/ingestion/common/`, mainly
`persons/person-merge-service.ts`, `persons/person-update.ts`, `steps/event-processing/*`,
`cookieless/cookieless-manager.ts`, and `nodejs/src/common/utils/{event.ts,db/utils.ts}`.

## Order of processing

1. Drop if the distinct id is over 400 characters. (Capture v0 already cut it to 200.)
2. Cookieless rewrite of distinct id, device id and session id.
3. Decide person processing from `$process_person_profile`.
4. Transformations, for example GeoIP.
5. Normalise: merge root `$set` and `$set_once` into `properties`, fill `$ip`, derive person properties.
6. Person merge, then person property update.
7. Group columns, then `$groupidentify`.
8. Write the event with a copy of the person's properties at that moment.

## Persons and merges

| Event | Trigger | Effect |
|---|---|---|
| `$identify` | `properties.$anon_distinct_id` present | Merge the anonymous person **into** the event's `distinct_id` |
| `$create_alias` | `properties.alias` truthy | Merge the person of `alias` into the event's `distinct_id` |
| `$merge_dangerously` | `properties.alias` truthy | Same, but also when the source is already identified |
| `$set` | always | Only updates person properties |

Rules for a merge of source S into target T:

- S equals T: nothing happens. posthog-node sends this when it only sets properties.
- Neither person exists: one person is created with both ids. One exists: the other id is added to it.
- Both exist: T survives. T's value wins for a property both have. S's distinct ids move to T.
- S already identified, for `$identify` and `$create_alias`: refused with an ingestion warning. The event itself is
  still stored.
- After `$identify`, `$create_alias` or `$merge_dangerously` the person is `is_identified = true`. It never reverts.
- An id that cannot be merged makes the merge a no-op with a warning; the event is still stored under its own id.

Ids that cannot be merged (`person-utils.ts`), each also when wrapped in single or double quotes:

- any case: `anonymous`, `guest`, `distinctid`, `distinct_id`, `id`, `not_authenticated`, `email`, `undefined`,
  `true`, `false`
- exact case: `[object Object]`, `NaN`, `None`, `none`, `null`, `0`, `undefined`, `$posthog_cookieless`
- blank ids, ids with NUL, ids over 400 code points

Capture v1 has its own wider list and turns person processing off for these, ignoring case: `0`, the all-zero uuid,
`[object object]`, `anonymous`, `anonymous-user`, `backend`, `distinct_id`, `distinctid`, `email`, `false`, `guest`,
`id`, `nan`, `none`, `not_authenticated`, `null`, `system`, `true`, `undefined`, `user`.

A person with no row gets the deterministic uuid `uuidv5("<team_id>:<distinct_id>", namespace)`; the namespace is in
`persons/person-uuid.ts`. This matters only when importing data from PostHog.

## Person properties

| Key in `properties` | Effect |
|---|---|
| `$set` | Overwrites |
| `$set_once` | Written only when the person lacks the key. Ignored for a key that the same event also has in `$set` |
| `$unset` | Array of keys, or an object whose keys count. Removes them |

- One event with `$set` and `$unset` of the same key: the key ends up removed if it existed, and set if it did not.
- `$exception` and `$$heatmap` never change person properties.
- Root-level `$set` and `$set_once` are merged into `properties`; the root wins on conflict.
- A new person also gets `$creator_event_uuid`.
- The event row stores the person's properties overlaid with its own `$set`.

### Properties copied from the event to the person

For each key below present on the event: `$set[key] = value` unless set explicitly, and, when the value is not null,
`$set_once["$initial_" + key without "$"]`.

- Device and page: `$app_build`, `$app_name`, `$app_namespace`, `$app_version`, `$browser`, `$browser_version`,
  `$device_type`, `$current_url`, `$pathname`, `$os`, `$os_name`, `$os_version`, `$referring_domain`, `$referrer`,
  `$screen_height`, `$screen_width`, `$viewport_height`, `$viewport_width`, `$raw_user_agent`
- Campaign: `utm_source`, `utm_medium`, `utm_campaign`, `utm_content`, `utm_name`, `utm_term`, `gclid`, `gad_source`,
  `gclsrc`, `dclid`, `gbraid`, `wbraid`, `fbclid`, `msclkid`, `twclid`, `li_fat_id`, `mc_cid`, `igshid`, `ttclid`,
  `rdt_cid`, `irclid`, `_kx`, `epik`, `qclid`, `sccid`, `oppref`, `bfcid`

Exceptions:

- A null clears the current value but is never stored as `$initial_*`. The browser sends every absent campaign
  parameter as an explicit null, so storing it would block the real first-touch value.
- `$os_name` is an alias: it fills `$os` when that is missing and is not kept on the person.
- `$is_server: true` (all server SDKs): `$os` and `$os_version` are not copied.

## Person processing modes

`$process_person_profile` must be a real boolean. Any other value is ignored with a warning.

| Value | Effect |
|---|---|
| absent or `true` | Full processing. The property is removed from the stored event |
| `false` | No person is created or updated. `$set`, `$set_once`, `$unset` and `$group_0` to `$group_4` are removed. `person_mode = propertyless` |
| `false` on `$identify`, `$create_alias`, `$merge_dangerously`, `$groupidentify` | The event is **dropped** |
| `false`, and the id belongs to a person created more than 1 minute before the event | `person_mode = force_upgrade`: linked to that person, still without properties |

posthog-js defaults to `person_profiles: "identified_only"`, so **most web traffic arrives with `false`**. Store the
events and count them by distinct id.

## Groups

- `$groups: {type: key}` on any event fills `$group_<index>`. Types get indexes 0 to 4 in order of first use; a sixth
  type is ignored. Types and keys may be up to 400 characters.
- `$groupidentify` needs `$group_type` and `$group_key`. `$group_set` must be an object, else the event is dropped.
  Properties merge into the existing group. `$group_set` does not change the person, but `$set`,
  `$set_once` and `$unset` on the same event do.
- Group columns are not filled when `$process_person_profile` is false.

## Cookieless mode

The client sends `$cookieless_mode: true`, `distinct_id: "$posthog_cookieless"` and null `$device_id` and
`$session_id`. The project must have it enabled, else the event is dropped.

- `distinct_id` becomes `cookieless_` plus unpadded base64 of a siphash of
  `"<team_id>-<ip>-<root domain>-<user agent>-<n>-<$cookieless_extra, first 100 chars>"`, keyed by a random 16-byte
  salt for that calendar day. `n` counts the `$identify` calls seen for that visitor.
- The day is the event's day in `$timezone`, else in the project timezone. Salts live in Redis and are deleted after
  use, 72 hours late at most, which is what makes the hash anonymous.
- `$device_id` comes from the same hash with `n = 0`. `$session_id` is a UUIDv7 that ends after 30 idle minutes.
- `$raw_user_agent`, `$ip` and `$host` are required, else the event is dropped. IP and user agent are removed after.
- `$create_alias` and `$merge_dangerously` are dropped.

The hash is internal, so another algorithm is compatible as long as ids are stable for a day.

## `historical_migration`

Set on the batch root. Events are routed to a separate queue so imports do not delay live data, and stored with the
flag. Handling is otherwise the same.

## Properties added or removed

| Property | Rule |
|---|---|
| `$ip` | Filled from the connection when absent. Removed when the project anonymises IPs |
| `$geoip_*` | Added by the GeoIP transformation from `$ip`, unless `$geoip_disable` is true. Server SDKs set that by default |
| `$sent_at` | Copy of `sent_at` |
| `$group_0` to `$group_4` | See groups |
| `$session_id` | Lower-cased when it is a UUID |
| `$elements`, `$elements_chain` | Moved to the `elements_chain` column. The browser sends the string when `elementsChainAsString` is set |
| `ph_product_tours`, `$product_tours_activated`, `$override_feature_flag_payloads` | Removed; they leak from older posthog-js |
| `token` | Stays in the stored properties of browser events |

Event names are cut to 200 characters.

## Other special events

| Event | Meaning |
|---|---|
| `$pageview`, `$pageleave` | Web analytics. Leave events carry `$prev_pageview_*` with duration and scroll depth |
| `$autocapture`, `$rageclick`, `$dead_click` | Clicks and form changes, with the elements chain and `$event_type` |
| `$web_vitals` | `$web_vitals_{LCP,CLS,FCP,INP}_value` and `_event` |
| `$feature_flag_called` | `$feature_flag`, `$feature_flag_response`, plus request id, version and reason. Experiments depend on it. PostHog can keep only the first per person, flag and value; that is off by default |
| `$experiment_exposure` | New exposure event for flags in config version 2 |
| `$exception` | `$exception_list`. Error tracking, v2 |
| `$snapshot`, `$snapshot_items` | Replay. Valid only on `/s/`. See [replay.md](replay.md) |
| `$performance_event` | Dropped by capture |
| `$$client_ingestion_warning` | Shown as an ingestion warning, not stored as an event |
| `$$heatmap` | Heatmap data |
| `survey shown` / `survey sent` / `survey dismissed` | Surveys. `survey shown` also sets `$survey_last_seen_date` on the person |
| `$opt_in`, `$screen`, `Application *` | Ordinary events |
