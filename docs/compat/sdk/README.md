# PostHog SDK wire compatibility

What an unmodified PostHog SDK sends when only its host is changed, and what it needs back.
Build capture, flags and replay from these files; you should not need to re-read PostHog.

| File | Read it when you build |
|---|---|
| [capture-v0.md](capture-v0.md) | `/e/`, `/i/v0/e/`, `/batch/`, `/capture/`, `/track/`, `/engage/`: decoding, limits, timestamps, errors |
| [capture-v1.md](capture-v1.md) | `/i/v1/analytics/events`: the only capture endpoint most current SDKs use |
| [client-behaviour.md](client-behaviour.md) | Any response code or header: what each SDK retries, drops or pauses on |
| [events.md](events.md) | Ingestion: identify, alias, groups, person properties, cookieless, added and stripped properties |
| [flags.md](flags.md) | `/flags/`, `/decide/`, local evaluation, hashing, matching |
| [replay.md](replay.md) | `/s/` and snapshot payloads |
| [config-and-assets.md](config-and-assets.md) | `/array/<token>/config`, scripts, surveys, early access, toolbar |
| [other-sdks.md](other-sdks.md) | Mobile, Go, Ruby, PHP, Java, .NET, Rust, Elixir |
| [otel-and-ai.md](otel-and-ai.md) | v3: logs, traces, metrics and AI capture |

Machine-readable cases are in [`fixtures/sdk/`](../../../fixtures/sdk/README.md). Capture, replay and flags were checked by
running PostHog's own MIT capture router and flags server; where a file is based on reading only, it says so.

## Sources

| Repository | Commit | Notes |
|---|---|---|
| PostHog/posthog | `91bf421c3992a75773e7b2a5194978f76b57fa22` | Server. `ee/` absent and never read. `rust/` is MIT |
| PostHog/posthog-js | `ac91809bf8df93d12c64957025277a41c9a5e53a` | posthog-js 1.467.5, posthog-node 6.13.3, core 1.74.1, react-native 5.6.0, web 4.14.8 |
| PostHog/posthog-python | `4b57eac8a01da15c8333d20f95291cb5a550f764` | 8.20.1 |

Paths such as `rust/capture/src/router.rs` are in the server repository. The SDK checkouts are newer than the
server checkout, so an SDK may accept a header the server does not send yet; those cases are pointed out.
**UNVERIFIED** marks anything neither executed nor read directly in source, with how to check it.

## Endpoints

Every path is served with and without a trailing slash unless noted. Serve both: SDKs disagree, and a redirect
is not safe (see breakage item 6).

| Endpoint | Methods | Called by | Scope | If missing or erroring |
|---|---|---|---|---|
| `/i/v1/analytics/events` | POST, OPTIONS | node, python, React Native, iOS, Android, Flutter, Go, Rust | **v1** | All capture from these SDKs stops. 404 is retried, then dropped (React Native keeps the events) |
| `/e`, `/i/v0/e` | GET, POST, OPTIONS | posthog-js | **v1** | No web events. 4xx loses the batch; 5xx is retried up to 10 times |
| `/batch` | GET, POST, OPTIONS | web-lite, Ruby, PHP, .NET, Elixir, Java, older versions of all | **v1** | No events from those SDKs |
| `/capture`, `/track`, `/engage` | GET, POST, OPTIONS | .NET single capture, hand-written clients, old SDKs | **v1** | Same handler as `/e` |
| `/s` | GET, POST, OPTIONS | posthog-js, iOS, Android, React Native, Flutter | **v1** | No replay. Events unaffected |
| `/flags` | GET, POST, HEAD, OPTIONS | All SDKs with remote evaluation | **v1** | Flags fall back to cached, bootstrapped or `undefined` |
| `/decide` | as `/flags` | posthog-java, pre-2025 SDKs | **v1** (cheap: alias plus older shapes) | Old SDKs have no flags or config |
| `/flags/definitions` | GET | node, python, Go, Ruby, PHP, .NET, Elixir, Rust | **v1** | Local evaluation off; SDK falls back to `/flags` |
| `/api/feature_flag/local_evaluation` | GET | Android server SDK, older server SDKs | **v1** (alias) | Same |
| `/api/projects/@current/feature_flags/<key>/remote_config` | GET | server SDKs, only when the app asks | **v1** | That one call fails |
| `/array/<token>/config` | GET | posthog-js, iOS, Android, React Native | **v1** | Autocapture extensions, replay and surveys stay off; events and flags still work |
| `/array/<token>/config.js` | GET | posthog-js with `opt_in_site_apps`, old snippets | **v1** | Falls back to `/config` |
| `/static/array.js` and `/array/<token>/array.js` | GET | HTML snippet users | **v1** | posthog-js never loads for snippet users |
| `/static/<script>.js`, `/static/<version>/<script>.js` | GET | posthog-js, on demand | **v1** for replay scripts, v2 for the rest | The feature that needed the script stays off |
| `/api/surveys` | GET | posthog-js, React Native | v2; **v1 must answer `{"surveys":[]}`** | Error logged, no surveys |
| `/api/early_access_features` | GET | posthog-js when the app asks | v2; v1 answers `{"earlyAccessFeatures":[]}` | Callback gets an empty list |
| `/api/web_experiments` | GET | posthog-js unless `disable_web_experiments` (default true) | v2 | Nothing |
| Toolbar: `/static/toolbar.js`, `/toolbar_oauth/*`, `/api/...` | GET, POST | posthog-js when launched from the app | v2 | No toolbar |
| `/i/v1/logs`, `/i/v1/traces`, `/i/v1/metrics` | POST, OPTIONS | see [otel-and-ai.md](otel-and-ai.md) | v3 | Batches dropped |
| `/i/v1/ai/events`, `/i/v0/ai`, `/i/v0/ai/otel` | POST, OPTIONS | see [otel-and-ai.md](otel-and-ai.md) | v3 | AI events lost |
| `/api/conversations/v1/widget/*`, `/api/messaging/*`, push subscriptions | various | support widget, e-mail, push | out of scope | Only those features |

## Behaviours most likely to break compatibility

1. **Most current SDKs only capture through `/i/v1/analytics/events`.** There is no fallback to `/batch/`.
2. **The v1 response must list every event uuid in `results`.** A missing map, a missing uuid or an unknown value
   counts as delivered, and the SDK deletes the event. **List every event that is not durably written as `retry`.**
3. **Answer success with exactly 200.** posthog-js and posthog-python 3 send events again after 202 or 204, and v1 SDKs
   lose them. In browsers 4xx, including 429 and 408, loses the batch at once. For overload answer **503 with
   `Retry-After: 30`**, and reserve log space: server SDKs give up after 90 s, and after 1 s without that header.
   See [client-behaviour.md](client-behaviour.md).
4. **gzip arrives without any hint from posthog-js**: `Content-Type: text/plain`, no `compression` parameter,
   no `Content-Encoding`. Detect the `1f 8b` magic bytes.
5. **The browser sends `Content-Type: text/plain` or a form body** to avoid a preflight. Never require JSON.
6. **Do not redirect capture requests.** v1 clients follow only 307/308 to the same origin; browsers break on CORS.
7. **Flag hashing must match bit for bit**, including the first-15-hex-digits rule, `<=` for rollout but `<` for
   variants, and an empty distinct id scoring 0 (but not for holdouts). Local evaluation in SDKs and the server must agree.
8. **CORS must mirror the request origin and headers with credentials allowed.** A `*` origin fails.
9. **Clock skew is corrected from `sent_at`**, whose place differs by endpoint and version. Without it, events from
   wrong clocks land at the wrong time.
10. **Unknown tokens are accepted with 200 on capture** but rejected with 401 on `/flags/`. Rejecting at capture with
    4xx makes browsers drop data for good.
11. **`quota_limited` in any posthog-js response body pauses that queue for 60 s.** Never emit it by accident.
12. **`/array/<token>/config` decides behaviour**: `supportedCompression` missing `gzip-js` turns gzip off, and
    `analytics.endpoint` moves event traffic to another path. **A missing `sessionRecording` does not stop recording**,
   only `false` does.
