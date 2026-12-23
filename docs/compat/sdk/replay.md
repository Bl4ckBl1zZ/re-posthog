# Session replay

Source: `rust/capture/src/events/recordings.rs`, `rust/capture/src/payload/recordings.rs`,
`nodejs/src/ingestion/pipelines/sessionreplay/parse-message-step.ts`,
`packages/browser/src/extensions/replay/external/lazy-loaded-session-recorder.ts`,
`packages/browser-common/src/replay/{event-compression,sessionrecording-utils}.ts`.

## Endpoint

`POST /s/`, also `/s`, GET and OPTIONS. PostHog serves it from a separate deployment, but SDKs call it on the same host.
The path comes from `sessionRecording.endpoint` in the remote config. posthog-js loads `/static/lazy-recorder.js` for it. Wire limit 25 MiB. Decoding, tokens, CORS and
error format are those of [capture-v0.md](capture-v0.md), without the extra base64 unwrap.

## Body

posthog-js sends an array; mobile SDKs do too. A single object also works. The `{"api_key", "batch"}` shape does not: 400.
The event name is not checked. Cases are in `fixtures/sdk/http/s/`.

```json
[{
  "event": "$snapshot",
  "uuid": "…",
  "timestamp": "2025-07-01T11:00:00.000Z",
  "sent_at": "2025-07-01T11:00:01.000Z",
  "properties": {
    "token": "phc_…",
    "distinct_id": "user-1",
    "$session_id": "0197c5a0-0000-7000-8000-000000000002",
    "$window_id": "0197c5a0-0000-7000-8000-000000000003",
    "$snapshot_bytes": 1234,
    "$snapshot_data": [ {"type": 4, "timestamp": 1751367600000, "data": {}} ],
    "$lib": "web"
  }
}]
```

| Field | Rule |
|---|---|
| `$session_id` | Required. String, at most 70 bytes, letters, digits and `-` only. Else 400 |
| `$window_id` | Defaults to the session id |
| `$snapshot_data` | Required. Array, or one object. Items of all events in the request are joined in order |
| `$snapshot_source` | `web` when absent; mobile SDKs send `mobile` |
| `$lib` | Else taken from a user agent that contains `posthog`, else `web` |
| `sent_at` | Read from the first event, **not** from a batch root, else from the query |

**The first event decides for the whole request**: token, distinct id, session, window and timestamp. SDKs never mix
sessions in one request, so do not split; but log it if you see it.

Output is one record per request: event `$snapshot_items` with `distinct_id`, `$session_id`, `$window_id`,
`$snapshot_source`, `$snapshot_items`, `$lib`, and `$snapshot_host` when present.

## Responses

| Case | Response |
|---|---|
| Stored | 200 `{"status":"Ok"}` |
| Over the recordings quota | 200 `{"status":"Ok","quota_limited":["recordings"]}`. posthog-js pauses for 60 s |
| `[]` | 400 `request holds no event` |
| Missing or bad fields | 400 `replay event submitted without snapshot data` / `… without session id` / `replay event has invalid session id` |

Turning recording off is done through the remote config, and **only an explicit `sessionRecording: false` does it**: a missing
key or a failed config request leaves the browser on its stored config for up to 1 hour. Triggers, masking and network
capture are described in [config-and-assets.md](config-and-assets.md#sessionrecording).

## Snapshot items

Items are rrweb events: `{type, data, timestamp}`, timestamps in milliseconds of the device clock.

| `type` | Meaning |
|---|---|
| 0, 1 | DomContentLoaded, Load |
| 2 | FullSnapshot |
| 3 | IncrementalSnapshot; `data.source` 0 is a mutation, 8 a stylesheet rule |
| 4 | Meta: `href`, `width`, `height` |
| 5 | Custom: `$session_options`, `$pageview`, `sessionIdle`, … |
| 6 | Plugin: `rrweb/console@1`, `rrweb/network@1` |

### Phones

Read in posthog-android 4.5.0, posthog-ios 4.7.0, posthog_flutter 6.7.0 and `@posthog/react-native-plugin` 3.1.0, which starts the
first two. All of them send pictures of the screen; boxes ("wireframes") with texts only come from older versions.

- A full snapshot has `wireframes` instead of a `node`. Each is a picture of one window, the lowest first: JPEG or WebP, PNG for the
  shade below a dialog. iOS and Flutter send every change as a full snapshot, Android as an update.
- When a window takes the place of another, Android removes the old one without its `parentId`. rrweb needs that, so the player adds it.
- iOS sends the text of a console line itself, Android a list with one text. PostHog finds only the second one by search, we find both.
- No `$window_id`, and no `$lib` from Android, which then comes from the user agent.
- One finger more is one `id` more, from 0. The player takes 0 as the page.

`tests/fixtures/mobile` has such requests, and tests send them through capture, storage and player. **Not tested on a phone or in an
emulator:** the making of the pictures and what is hidden in them, how often they come and how large they are, sending in the
background, after a crash or without a network, and the SDKs of iOS as a whole, whose requests here are written by hand.

### Compression inside the payload

With `session_recording.compress_events` (default true) some items carry `"cv": "2024-10"`:

- type 2: the whole `data` is a string.
- type 3, source 0: `data.texts`, `data.attributes`, `data.removes`, `data.adds` are strings.
- type 3, source 8: `data.adds` and `data.removes` are strings, when present.

Each string is gzip bytes stored one byte per character (Latin-1, U+0000 to U+00FF), **not base64**, holding JSON.
To decode: take each character's code as a byte, gunzip, parse. Such strings contain NUL and control characters, so
do not use Postgres `text`, and do not "fix" the encoding. Items without `cv` are plain. One recording may mix both.

This compression is inside a body that is itself gzipped.

## Chunking and order

- The browser buffers and sends after 2 s, or when the buffer would pass 943,718 bytes (0.9 MiB).
- A buffer over 6.6 MB is split in halves, one request each, unless it is a single item.
- Console strings are cut to 2,000 characters and 10 strings per call.
- On unload, or when a retry overtakes a new batch, **requests arrive out of order**. Sort by item timestamp when
  playing back. The payload has no sequence number.
- Retries can deliver a batch twice. Deduplicate by event `uuid`.

## Sessions and windows

`$session_id` is a UUIDv7. The client starts a new one after 30 minutes idle (60 s to 10 h configurable) or after 24
hours. `$window_id` identifies a tab. The recorder stops sending after 5 idle minutes and takes a new full snapshot on
return, and also every 5 minutes. A session can thus contain several full snapshots per window.

## Ingestion rules

- Clock skew: `sent_at` minus receipt time, **rounded to the nearest 5 minutes**, is subtracted from every item. The
  rounding keeps items of one session in order.
- Items without a positive `timestamp` are skipped. None left: the message is dropped.
- First or last item 7 days or more from now: dropped.
- Session ids that are UUIDs are lower-cased. At most 64 MiB decompressed.

## Limits worth keeping

An uncompressed item can nest 50 DOM levels, a compressed one 100. Give your JSON parser a depth limit above 128 for
requests; a DOM level costs two JSON levels.
