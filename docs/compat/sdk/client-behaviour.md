# What clients do with your response

This decides when the server may reject. "Lost" means the SDK deletes the events.

## Our choice

- **Success is always exactly 200**, with a JSON body, never 202 or 204. posthog-js and posthog-python 3 send the same
  events again after a 202 or 204, and on v1 a 2xx without `results` loses the batch.
- **Overload: 503 with `Retry-After: 30`.** Never 429 (loses browser data) or 408 (loses browser and python 3 data).
- **503 only delays loss, it does not prevent it.** Reserve space in the event log, so that a 503 is rare and short:
  server SDKs give up after 90 s at best, and current ones after less than a second without the header.
- Discarding on purpose (quota): 200. On `/e/` and `/s/` add `"quota_limited":["events"]` or `["recordings"]`; on v1
  answer `drop` per event.
- Discarding a bad request: 400, or 401 for a bad token. Every SDK deletes the events.

## How long clients keep trying

Measured with `fixtures/sdk/tools/capture/retry_probe.mjs`: one event, the same answer every time, then a server that works
again. "Kept" means that the event arrived afterwards.

| Client | Attempts under constant 503 | Time until lost | `Retry-After` |
|---|---|---|---|
| posthog-node 6.13.3 | 4 | 0.8 s; **3 s with `Retry-After: 1`, 90 s with 30** | Obeyed, counted up to 30 s |
| posthog-python 8.20.1 | 4 | 0.7 s; the same with the header | Obeyed, counted up to 30 s |
| posthog-node 4.18.0 | 4 | 9 s (3 s apart) | Ignored |
| posthog-js-lite 4.14.8 | 4 | 9 s (3 s apart) | Ignored |
| posthog-python 3.25.0 | 4 | Up to 7 s, random | Ignored |
| posthog-js 1.467.5 (from source) | 11 | About 50 min, **if the page stays open** | Obeyed when it can be read, see below |
| React Native 5.6.0 (from source) | One per flush, no limit | **Kept** in a stored queue | Obeyed |

| Answer | node 6, v1 | python 8, v1 | node 4, `/batch/` | lite, `/batch/` | python 3, `/batch/` |
|---|---|---|---|---|---|
| 503, 429 | 4 attempts, lost | 4 attempts, lost | 4, lost | 4, lost | 4, lost |
| 408 | 4, lost | 4, lost | 4, lost | 4, lost | **1, lost** |
| 404 | 4, lost | 4, lost | 4, lost | 1, lost | 1, lost |
| 400 | 1, lost | 1, lost | 4, lost | 1, lost | 1, lost |
| 202, 204 | **1, lost** | **1, lost** | Success | Success | **4 times the same events** |
| Connection cut | 4, then **kept** | 4, lost | 4, then **kept** | 4, then **kept** | 4, lost |
| v1: 200 without `results`, or a uuid missing in it, or an unknown `result` | 1, counts as delivered | 1, counts as delivered | | | |

The node clients keep events after a network error, but not after a 503.

**When we are slow.** Under overload the server lets requests wait and does not refuse them for that: four 503 lose the
events of the older clients within 10 s, four time outs take a minute or more. Read in the installed versions, not measured:

| Client | Time limit | After 4 attempts without an answer |
|---|---|---|
| posthog-js 1.467 | 60 s | Lost |
| posthog-node 6 and 4 | 10 s | Kept in the queue |
| posthog-python 8 and 3 | 15 s | Lost |

All repeat with the same uuids, but posthog-python 3.25 sends none unless the program gives one. Each arrival then gets a
new uuid, as at PostHog, so a repeat after a time out can be stored twice. An idea for later: derive the uuid from the
time, name, distinct id and properties of the event.

**When the queue is full**

| Client | Limit | Then |
|---|---|---|
| posthog-node 6.13.3 | 10,000 events | The oldest is dropped |
| posthog-node 4.18.0, posthog-js-lite, React Native | 1,000 | The oldest is dropped |
| posthog-python 8.20.1 and 3.25.0 | 10,000 | The **new** event is refused |
| posthog-js | None | |

While a client waits for `Retry-After: 30` its queue fills, so an event-heavy server loses data sooner than after 90 s.

## posthog-js 1.467.5

Source: `packages/browser/src/{request,retry-queue,request-queue,rate-limiter}.ts`.

- **Success is status 200 only.** Everything else below 400, and everything from 500 up, is retried. So 204, 202, 206
  and redirects are retried and duplicate events. (`/e/?beacon=1` returns 204, but current posthog-js does not send
  `beacon=1`.)
- **400 to 499 is never retried**, including 408 and 429.
- Retries: 10 at most, so 11 attempts over about 50 minutes; 3 at most when there was no HTTP response (status 0).
  **A request that takes longer than 60 s is aborted and counts as status 0**, so a slow server loses data after 4
  attempts. The delay is 3 s times 2^n ±25 %, capped at 30 minutes. A due queue is polled every 3 s. Retries add
  `retry_count=<n>` to the URL.
- `Retry-After` raises the delay, counted up to 30 s, but a browser can read it only when CORS exposes it. PostHog's v0
  routes do not. **Expose it on `/e`, `/i/v0/e` and `/s`**: `Access-Control-Expose-Headers: retry-after`.
- The retry queue is in memory. When the page closes, everything in it goes out once by beacon and **the answer is never
  read**: a 503 at that moment loses the events. Only replay requests with a full snapshot survive a reload.
- The first `$pageview` goes to `/e/` as soon as the page loads, before the config arrives. Only later requests use
  `analytics.endpoint`. Serve both paths whatever the config says.
- When the browser is offline, sending waits for the `online` event.
- Quota: `quota_limited: ["events"]` or `["recordings"]` in a response body stops that queue for 60 s; events
  captured meanwhile are discarded.
- Client-side limit: 10 events per second, burst 100. Over it, events are discarded and one
  `$$client_ingestion_warning` is sent.
- The queue is sent every 3 s (`request_queue_config.flush_interval_ms`, 250 to 5000).
- Page unload: `sendBeacon` with a Blob. The browser limits beacons to 64 KiB, so batches are split. The result is
  never read. Beacons carry cookies, need no preflight, and use base64 (`compression=base64`) when gzip is off. Regular fetches use `keepalive` below 52,428 bytes.
- `/flags/`: one retry after 500 ms, only for 502, 504 and timeouts. Three failures without an HTTP response stop
  further refreshes until the network changes.

## v1 capture SDKs (node, python, React Native; the same contract in iOS, Android, Flutter, Go, Rust)

Source: `packages/core/src/capture-v1/`, `posthog/capture_send.py`.

| Response | Action |
|---|---|
| 200 with `results` | `ok`, `warning`, `drop` finish the event. `retry` is sent again, alone |
| 2xx without a readable `results`, or without a uuid that was sent, or with an unknown `result` | **Counts as delivered.** The event is gone |
| 404, 408, 429, 500, 502, 503, 504 | Whole batch retried |
| 400, 401, 402, 413, 415 | Lost. node and the mobile SDKs first split a batch that got 413 |
| 307, 308 to the same origin | Followed, at most 5 times. Any other redirect is a failure |
| Network error or timeout | Retried |

| | posthog-python 8.20.1 | posthog-node 6.13.3 |
|---|---|---|
| Send when | 100 events or 5 s | 20 events or 5 s |
| Events per request | 100, about 5 MiB | 100 |
| Retries | 3 | 3 |
| Backoff | 0.1 s × 2^n ±25 %, at most 30 s | 0.1 s doubling, at most 30 s |
| `Retry-After` | A minimum, counted up to 30 s | A minimum |
| Compression by default | None | gzip |
| Request timeout | 15 s | 10 s |

**React Native 5.0.0 and newer** (`packages/react-native/src/posthog-rn.ts`, read, not run) sends to
`/i/v1/analytics/events` with one attempt per flush. Events that got a network error, 404, 408, 429, 500, 502, 503 or
504, or a per-event `retry`, stay in the stored queue and are sent again after 1 s doubling to 30 s, or after
`Retry-After`. 401 deletes them.

## `/batch/` SDKs

Source: `packages/core/src/posthog-core-stateless.ts` for web-lite; others in [other-sdks.md](other-sdks.md). Older
versions also use `/batch/`: React Native before 5.0.0, and for example posthog-node 4 and posthog-python 3.

web-lite retries network errors, 408, 429 and every 5xx. Any 2xx is success. After the retries, events that failed with
a network error stay queued, while events that failed with an HTTP status are lost. 413 halves the batch size and tries
again.

## Feature flag calls from server SDKs

| Call | Behaviour |
|---|---|
| `POST /flags/` | node: 3 s timeout, one retry on network error, 502, 504. python: one retry after 0.3 s on connection error, timeout, 502, 504 |
| `quotaLimited: ["feature_flags"]` in a 200 | No flags are returned to the app; an error is recorded on `$feature_flag_called` |
| `GET /flags/definitions` 200 | `flags` must be present, else the response is ignored |
| 304 | Cached definitions stay |
| 401 | python clears its definitions. node keeps them and polls less often |
| 402 | **Both clear all definitions**, so every local flag turns off |
| 403, 429 | node backs off and keeps its cache. python keeps its cache |
| 5xx, network error | Cache kept, tried again at the next poll (30 s) |

Send a transient failure on definitions as 503, never as 401 or 402.
