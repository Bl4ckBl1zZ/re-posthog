# For the pages: what the server has from v0.2.2 on

Written on 2026-12-24 for four rows of [LEFT.md](../LEFT.md). The types are in `web/src/api/schema.d.ts`. Not compiled or tested before the round of v0.2.2.

## Keys of a project (1-shell, 35)

`GET /api/environments/{id}/project_secret_api_keys/`, and the answers of `POST`, `PATCH` and `roll/`, have three new fields:

```json
{"created_by": {"uuid": "…", "name": "Ann", "email": "ann@example.com", "picture": null},
 "last_rolled_at": "2026-12-24T10:00:00Z", "expires_at": null}
```

- `created_by` is null for keys from before, and for people who have left the organisation. `last_rolled_at` is null until the first new value.
- `POST` and `PATCH` take `expires_at`: a time in the future, or null for no end. Absent in `PATCH`: it stays. A time in the past gives 400 with `attr: "expires_at"`.
- An expired key stays in the list until it is revoked, so show that it has ended. A new value does not change when it ends.

## Recordings by mouse activity (4-people-replay, 9)

`GET /api/projects/{id}/session_recordings` takes `mouse_activity_count_min`, a whole number, beside `click_count_min` and `keypress_count_min`. With `match=any` it is one of the choices. It counts what the rows show as `mouse_activity_count`.

## Destinations (6-logs-ai-rest, 85)

**"Until N events":** `masking` has one more field, `events`, from 2 to 1,000,000, or null or absent for none.

```json
{"by": "person", "seconds": 3600, "events": 100}
```

The first event is sent, and the next one after an hour or after 100 events, whichever comes first: of 250 events in the hour the 1st, the 101st and the 201st.

**Another content for some events:** `mappings`, a list of at most 20, in the destination, in `POST`, `PATCH` and `destinations/test`. In `PATCH` it is the whole list.

```json
{"mappings": [{"filters": {"events": [{"id": "paid"}]}, "inputs": {"text": "{person.name} has paid"}}]}
```

- The filters of the destination still decide which events are sent at all. The first mapping that fits gives its inputs, and what it does not have comes from the destination. One event is sent once, also if several fit. In PostHog each mapping sends for itself.
- `filters` are as in a destination: `events`, `actions`, `properties`, `filter_test_accounts`. Empty ones fit every event.
- Not possible in a mapping: `url` and everything that is secret. Null for an input means empty.
- Errors name the place: `mappings.0.inputs.text`, `mappings.0.filters`.

## Order of tool calls (6-logs-ai-rest, 60)

`GET /api/projects/{id}/ai/tools/order/` with the same filters as `ai/tools/`, `sort` is `count` or `traces`:

```json
{"results": [{"before": null, "after": "search", "count": 12, "traces": 12},
  {"before": "search", "after": "read", "count": 9, "traces": 7},
  {"before": "read", "after": null, "count": 7, "traces": 7}], "has_more": false}
```

`before: null` is the start of a trace, `after: null` its end. With `tool=read` only the steps to and from this tool come. Calls without a trace are not in it.

## Also changed

- `/_health` and the page of the server say the real version, `0.2.2`.
- An address below `/api/` that a page loads as a picture, a style, a frame and so on does not get the session any more (401), except the pictures of people, organisations and projects. `fetch` and links that open or download are as before.
- Every error has `cache-control: no-store`.
- `$pageview_count`, `$autocapture_count`, `$screen_count` and `$num_uniq_urls` of sessions are fast, also in SQL, as soon as a job has filled them for old sessions.
