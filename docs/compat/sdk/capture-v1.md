# Capture v1: `/i/v1/analytics/events`

Source: `rust/capture/src/v1/**`; clients `packages/core/src/capture-v1/`, `posthog/capture_send.py`.
Every rule here was checked by running PostHog's router: cases are in `fixtures/sdk/http/i-v1-analytics-events/`.
`/i/v1/ai/events` uses the same protocol and is v3, see [otel-and-ai.md](otel-and-ai.md).

POST and OPTIONS, with and without a trailing slash. Other methods get 405. The limit is 10 MiB compressed and
50 MiB decompressed.

## Request headers

| Header | Rule |
|---|---|
| `Authorization: Bearer <project token>` | Missing: 401 `missing_authorization`. Another scheme: 400 `invalid_header_value`. Bad token, same rules as v0: 401 `invalid_api_token` |
| `PostHog-Sdk-Info: <lib>/<version>` | Required. The first 200 characters are used |
| `PostHog-Attempt` | Required integer, 1 or more. Retries of one batch raise it |
| `PostHog-Request-Id` | Required UUID, unchanged across retries of the same batch. Echoed in the response headers |
| `PostHog-Request-Timestamp` | Required RFC 3339. This is the client clock used for skew |
| `Content-Type: application/json` | Required, parameters allowed. Missing: 400. Anything else: 415 |
| `Content-Encoding` | `gzip`, `deflate` (zlib), `br`, `zstd` or absent. Anything else: 415 |
| `User-Agent` | Required. Missing: 400 `missing_required_headers` |

The token appears only in the header, never in the body or query.

## Request body

```json
{
  "created_at": "2025-07-01T11:00:00.000Z",
  "historical_migration": false,
  "batch": [
    {
      "event": "signup",
      "uuid": "0197c5a0-0000-7000-8000-000000000001",
      "distinct_id": "user-1",
      "timestamp": "2025-07-01T10:59:59.000Z",
      "session_id": "0197c5a0-0000-7000-8000-000000000002",
      "window_id": "0197c5a0-0000-7000-8000-000000000003",
      "options": {
        "process_person_profile": true,
        "cookieless_mode": false,
        "disable_skew_correction": false,
        "product_tour_id": null
      },
      "properties": {"plan": "pro"}
    }
  ]
}
```

- `created_at` and `batch` are required, and on each event `event`, `uuid`, `distinct_id` and `timestamp`, all strings.
  One absent or of the wrong type rejects the **whole request** with 400 `request_parsing_error`. `historical_migration`, `capture_internal`, `session_id`, `window_id` and
  `options` are optional.
- SDKs lift `$session_id`, `$window_id`, `$process_person_profile`, `$cookieless_mode` and `$ignore_sent_at` out of
  properties into these fields. Put them back when you normalise, or later steps will not see them.
- Booleans in `options` are read leniently (`"true"`, `1`).
- `created_at` must be RFC 3339 with a zone, else 400 `invalid_batch`. It is not used for skew.
- `uuid` is required on every event and must be valid. One bad uuid rejects the whole request with 400. Upper case, no
  hyphens and surrounding spaces are accepted; **the key in `results` is always lower case with hyphens**.
  When a uuid appears twice, the first is kept and `duplicates_dropped` is reported.
- Spaces around `distinct_id`, `uuid` and the token are cut off, unlike in v0. The event name, `session_id` and
  `window_id` keep them. A `distinct_id` of spaces only is `missing_distinct_id`.
- `properties` may be absent, but `null` or another type drops the event.
- `timestamp` must be RFC 3339 **with a zone**, else the event is dropped. Skew: `now + (timestamp - PostHog-Request-Timestamp)` unless
  `disable_skew_correction`. More than 23 hours ahead becomes `now`.

## Success response

200, even when single events are refused:

```json
{"results": {"0197c5a0-0000-7000-8000-000000000001": {"result": "ok"}}}
```

`result` is `ok`, `warning`, `drop` or `retry`, with optional `details`. If any event is `retry`, the response also
has `Retry-After: 1`, and the SDK resends only those events. The status stays 200 even when every event is `retry`.

**SDKs count a uuid that is missing from `results`, and any `result` they do not know, as delivered.** So list every event
of the request, and answer `retry` for each one that is not durably written. Never answer `ok` before the write.

| `result` | `details` |
|---|---|
| `retry` | `not_persisted`: the log could not take the event |
| `drop`, by the log | `event_too_big`; `rejected`: refused for good; `serialization_failed` |
| `drop`, by validation | `missing_event_name`, `event_name_too_long` (over 200 bytes), `missing_distinct_id`, `distinct_id_too_large` (over 200 bytes), `invalid_event_timestamp`, `malformed_event_properties`, `invalid_options`, `dropped_performance_event`, `event_restriction_drop`, `non_historical_import_drop`, `misrouted_event`; over a product quota `exceptions_over_quota`, `survey_responses_over_quota`, `llm_events_over_quota` |
| `warning` / `ok` | `person_processing_disabled`, for a distinct id on the placeholder list in [events.md](events.md) |

Cases: `sink-*` in the fixtures. `serialization_failed` was read, not run (`rust/capture/src/v1/analytics/process.rs`).

Unlike v0, an empty name, empty distinct id or bad timestamp does not reject its neighbours, and a long distinct id is dropped instead of truncated.

## Error responses

JSON `{"error": code, "error_description": text, "error_uri": url}`.

| Status | Codes | `Retry-After` |
|---|---|---|
| 400 | `missing_required_headers`, `invalid_header_value`, `request_decoding_error`, `request_parsing_error`, `empty_body`, `empty_batch`, `invalid_batch`, `missing_event_uuid`, `invalid_event_uuid` | |
| 401 | `missing_authorization`, `invalid_api_token` | |
| 402 | `billing_limit_exceeded` | |
| 408 | `request_timeout`, `body_read_timeout` | 1 |
| 413 | `payload_too_large` | |
| 415 | `unsupported_content_type`, `unsupported_encoding` | |
| 500, 503, 504 | `error_description` is only the standard reason phrase | 1 |

402 is terminal in every SDK: the batch is thrown away. Use it only when losing the data is intended.

## CORS

POST and OPTIONS, echoed origin and headers, credentials allowed, `Access-Control-Expose-Headers: retry-after`.

SDKs also read a `PostHog-Max-Event-Bytes` response header to learn the event size limit. The server at the recorded
commit does not send it, so it is optional.
