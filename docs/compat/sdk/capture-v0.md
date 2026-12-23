# Capture v0: `/e/`, `/i/v0/e/`, `/batch/`, `/capture/`, `/track/`, `/engage/`

Source: `rust/capture/src/{router,v0_endpoint,v0_request,token,utils,api}.rs`, `rust/capture/src/payload/`,
`rust/common/types/src/{event,timestamp}.rs`.

Every rule here was checked by running PostHog's router: cases are in `fixtures/sdk/http/{e,i-v0-e,batch,…}`.

All six paths share one handler. Differences are listed under "Path differences".

## Request

- Methods: GET, POST and OPTIONS on every path. A GET may carry its payload in `?data=` or in a body.
- Wire limit 20 MiB (`BATCH_BODY_SIZE`); decompressed limit 25 MiB (`event_payload_size_limit`, 26,214,400).
- A single event over about 1 MB fails at the Kafka producer (`message.max.bytes` 1,000,000) and gives 413.

### Query parameters

| Name | Meaning |
|---|---|
| `compression` | `gzip` or `gzip-js`; `lz64` or `lz-string`; `base64` or `b64`. Case-insensitive. Unknown values are ignored |
| `_` or `sent_at` | Client send time, integer milliseconds. Used only when the year is after 2020 |
| `data` | Payload, for GET |
| `beacon` | `1` turns a successful reply into 204 with an empty body |
| `ver`, `ip`, `retry_count` | Accepted and ignored |

### Decoding order

1. Take `data` from the query if it is not empty, else the body. Neither: 400 `request missing data payload`.
2. If the text looks strictly like base64 (first 128 characters in the alphabet, length divisible by 4), decode it.
   If that fails, continue with the original.
3. If `Content-Type` is **exactly** `application/x-www-form-urlencoded` (no `; charset`), the first 128 bytes must
   contain `data=`, `_=`, `ip=` or `compression=`, else 400 `expected form data in POST request payload`.
   Read `data` and `compression`. Spaces in base64 become `+`.
4. Compression hint: query, then form field, then `Content-Encoding` (same names as the query).
5. Decompress. gzip applies when hinted **or** when the bytes start `1f 8b`. lz64 is lz-string base64 over UTF-16.
   Because step 2 has already unwrapped it, a raw `compression=lz64` body fails with 400; lz64 works only in a form.
   Accepting both is harmless.
   No hint and no magic: treat as UTF-8 text.
6. Only on `/e`, `/capture`, `/track`, `/engage`: if the result still looks like base64, decode once more.
   `/batch` and `/i/v0/e` do not do this.

`Content-Type` is otherwise irrelevant. `text/plain`, `application/json` and none at all behave the same.

### Body shapes

Tried in this order, first match wins:

| Shape | Form |
|---|---|
| Array | `[event, ...]` |
| Batch | `{"api_key" or "token": string, "batch": [event, ...], "historical_migration"?: bool, "sent_at"?: string}` |
| One | `event` |
| Engage | An event with no `event` name. Valid only on `/engage`, where it becomes `$identify` |

`$token` is not accepted for a batch. A batch without a token does not match Batch and falls through to an error.

Event fields: `event`; `distinct_id` or `$distinct_id` (any JSON); `token`, `$token` or `api_key`; `uuid`;
`properties` (object, or absent); `timestamp` (string); `offset` (integer ms); `$set`; `$set_once`. Unknown root fields are dropped,
**including a root-level `$unset`**, which therefore works only inside `properties`.

### Token

- Batch: the root token, and it wins over tokens on events.
- Otherwise: root `token`/`$token`/`api_key` of the event, else `properties.token`.
- Two different tokens in one array: 401 `batch submitted with inconsistent api_key values`.
- Valid means: not empty, at most 64 bytes, ASCII, no NUL, and none of the prefixes `phx_` (personal),
  `phs_`, `pha_`, `phr_`, `phh_`, `phe_` (secret). **The project is not looked up**; an unknown token gets 200.

### distinct_id

Root value, else `properties.distinct_id`. Missing, null or blank is 400. Numbers, booleans and objects are turned
into their JSON text. NUL becomes U+FFFD. Surrounding whitespace is kept. Cut to 200 characters, not bytes.

### uuid

A client uuid is kept. An empty string counts as missing. A malformed uuid fails the whole request with 400.
A missing uuid is replaced by a UUIDv7 based on the event timestamp.

### Timestamps

`now` is server receipt time. `sent_at` comes from the batch root or the query; on these endpoints a per-event
`sent_at` is ignored.

1. `timestamp` and `sent_at` present, and `properties.$ignore_sent_at` not true: `now + (timestamp - sent_at)`.
2. `timestamp` only: used as is.
3. No `timestamp`: `now`. If `offset` is present: `now - offset` milliseconds, whatever else was sent.
4. More than 23 hours after `now`: replaced by `now`.
5. Year below 0 or above 9999: replaced by the Unix epoch. Unparseable: `now`.

There is no lower limit; a 1990 timestamp is stored. Accepted text includes RFC 3339, `+03` style offsets and the
formats of the `dateparser` crate. Example: now 12:00:00, sent_at 12:00:10, timestamp 11:00:00 gives 10:59:50.

A timestamp without a zone is read in the server's local zone, so **run the server in UTC**. A date without a time gets
the current time of day.

### JSON that is refused

All of these give 400 for the whole request: `"properties": null`, a number as `timestamp`, a number as token, a
duplicated root key such as `event` twice, an unpaired surrogate escape (`"\ud83d"`), and a number that does not fit a
double (`1e400`). A NUL character inside a property is accepted and kept. Integers above 2^53 keep their digits.

## Success responses

| Case | Response |
|---|---|
| Normal | 200, `application/json`, `{"status":"Ok"}` |
| `beacon=1` | 204, empty |
| Project over its event quota | 200 `{"status":"Ok"}`; events silently dropped |
| Only `$performance_event` in the batch | 200 `{"status":"Ok"}`; dropped |
| Any OPTIONS, preflight or not | 200, empty body |

Always answer 200, never 202 or 204 except for `beacon=1`: see [client-behaviour.md](client-behaviour.md).

## Error responses

Body is plain text, exactly the string shown. One bad event rejects the whole request.

| Status | Body |
|---|---|
| 400 | `failed to decode request: ...` / `failed to parse request: ...` / `failed to hydrate events from request: ...` |
| 400 | `request holds no event` / `request missing data payload` |
| 400 | `event submitted with an empty event name` / `event submitted without a distinct_id` |
| 400 | `event submitted with invalid cookieless mode` (`$cookieless_mode` present and not a boolean) |
| 401 | `event submitted without an api_key` / `batch submitted with inconsistent api_key values` |
| 401 | `API key is not valid: <empty, not_ascii, too_long, personal_api_key, secret_key or null_byte>` |
| 408 | `client stopped sending data` |
| 413 | `maximum event size exceeded: ...` |
| 429 | `rate limited` |
| 503 | `transient error, please retry` (the log did not take an event) / `service unavailable: ...` |
| 500 | `internal server error` |

When the log refuses one event of a batch, the whole request fails: 503 when it may work later, 413 when the event is too
large, 400 `invalid event could not be processed` otherwise. Events already written are then sent again, so deduplicate by
uuid. Fixtures: `batch/sink-*`. For an event that is too large, PostHog stops there: those before it are normally stored,
and those after it are never sent to the log. We store all the others, since not every SDK sends them again after 413.

For overload we answer 503 with `Retry-After: 30`; 429 and 408 lose data. The reasons and limits are in
[client-behaviour.md](client-behaviour.md).

## Path differences

| Path | Difference |
|---|---|
| `/engage` | Accepts events without a name and stores them as `$identify` |
| `/e`, `/capture`, `/track`, `/engage` | Extra base64 unwrap after decompression |
| `/batch`, `/i/v0/e` | None of the above |

An unknown path is 404 with an empty body. `/`, `/_readiness` and `/_liveness` are health endpoints.

## CORS

Methods GET, POST, OPTIONS. `Access-Control-Allow-Origin` echoes `Origin`, `Access-Control-Allow-Headers` echoes the
requested headers, `Access-Control-Allow-Credentials: true`. Every OPTIONS is answered 200 with an empty body by
the CORS layer. PostHog exposes no response headers here. **Add `Access-Control-Expose-Headers: retry-after`** on `/e`,
`/i/v0/e` and `/s`, else posthog-js cannot see our `Retry-After`. Browsers reject `*` together with credentials, so echoing is required. No cookies are set or read, but
posthog-js does send some: its unload beacon is a credentialed request.

## Server-side splitting

- `$$heatmap`: an event with `$heatmap_data`, or with `$prev_pageview_pathname` and `$current_url`, also yields a
  separate `$$heatmap` event. Heatmaps are v2, but strip the data so it does not bloat events.
- `$exception`, `$$client_ingestion_warning`, `$$heatmap` and `$ai_*` events go to their own queues.
- `properties.capture_internal` present: the stored IP becomes `127.0.0.1`.
- Client IP: leftmost `X-Forwarded-For` entry, else the socket address.
- Abuse limit: 300,000 events per 60 s for one token and distinct id. Over it, events are kept but person processing
  is turned off. It is not a rejection.
