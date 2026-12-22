# Remote config, scripts, surveys, early access, toolbar

Source: `rust/hypercache-server/src/api/`, `posthog/models/remote_config.py`,
`products/{surveys,early_access_features,experiments}/backend`, and in posthog-js `packages/browser/src/remote-config.ts`
and `entrypoints/external-scripts-loader.ts`.

## `GET /array/<token>/config`

200 JSON, `Cache-Control: public, max-age=300`, `Vary: Origin, Referer`. Unknown token: 404. Malformed token: 400.
OPTIONS: 204. Anything else under `/array/<token>/`: 404. CORS echoes the origin.

If it fails, posthog-js still captures events and loads flags, but starts none of the features that need remote
configuration. Replay is the exception: it goes on with the last config it has stored, see below.

| Key | Type | Meaning and value for v1 |
|---|---|---|
| `supportedCompression` | string[] | `["gzip","gzip-js"]`. Without `gzip-js` the browser sends base64 or plain JSON |
| `analytics` | `{endpoint}` | PostHog sends `/i/v0/e/`. Omit to stay on `/e/` |
| `hasFeatureFlags` | bool | `false` makes posthog-js skip `/flags/` entirely |
| `elementsChainAsString` | bool | `true`: autocapture sends `$elements_chain` as text |
| `autocapture_opt_out` | bool | `true` turns autocapture off |
| `capturePerformance` | false or `{network_timing, web_vitals, web_vitals_allowed_metrics}` | |
| `sessionRecording` | false or object | Below |
| `surveys` | false or survey array | `false` in v1 |
| `heatmaps`, `captureDeadClicks`, `autocaptureExceptions`, `productTours`, `conversations` | bool or object | `false` in v1 |
| `errorTracking`, `logs`, `push` | object | `logs: {"captureConsoleLogs": false}` |
| `siteApps` | array | `[]` |
| `defaultIdentifiedOnly` | bool | `true`. posthog-js 1.207.1 and older default to `person_profiles: "always"` without it |
| `quotaLimited` | string[] | `["recordings"]` goes with `sessionRecording: false` |

Never send the internal keys `siteAppsJS` and `sessionRecording.domains`. When `domains` is not empty and the request's
`Origin` or `Referer` does not match, send `sessionRecording: false`.

### `sessionRecording`

```json
{
  "endpoint": "/s/", "recorderVersion": "v2", "version": 1,
  "consoleLogRecordingEnabled": false, "sampleRate": null, "minimumDurationMilliseconds": null,
  "linkedFlag": null, "networkPayloadCapture": null, "masking": null,
  "urlTriggers": [], "urlBlocklist": [], "eventTriggers": [], "triggerMatchType": null,
  "scriptConfig": null, "recordCanvas": false, "canvasFps": null, "canvasQuality": null
}
```

**Only an explicit `sessionRecording: false` stops recording.** When the key is missing, or the config request fails, the
browser uses the config it stored earlier, for up to 1 hour after it was received; a recording that already runs goes on
until the page is loaded again. Without a stored config, or with an older one, recording does not start. `false` also
overwrites the stored config. So always send the key.

| Key | Shape |
|---|---|
| `sampleRate` | Decimal **string** `"0.5"`, or null. 1 is sent as null |
| `canvasQuality` | Decimal string; PostHog sends `"0.4"`, with `canvasFps` 3, when `recordCanvas` is true |
| `minimumDurationMilliseconds` | Integer or null |
| `linkedFlag` | `"flag-key"`, `{"flag": "flag-key", "variant": "test"}` or null. Convert it from the stored `{"id", "key", "variant"}` |
| `urlTriggers`, `urlBlocklist` | `[{"url": "<regex>", "matching": "regex"}]`. The regex is JavaScript, searched in the full URL. Another `matching` never matches |
| `eventTriggers` | `["event name"]` |
| `triggerMatchType` | `"any"`, `"all"` or null, which works as `all`: how `linkedFlag`, triggers and sampling combine |
| `masking` | `{"maskAllInputs": bool, "maskTextSelector": css, "blockSelector": css, "mobile": {"maskAllText": bool, "maskAllImages": bool}}`, all optional, or null. The app's own settings win per key. `maskAllInputs` is true when absent |
| `networkPayloadCapture` | `{"recordHeaders": bool, "recordBody": bool}` or null. `false` in the app wins. Timing comes from `capturePerformance` |
| `scriptConfig` | `{"script": "<name>"}` or null. **Null loads `lazy-recorder`**, the default |
| `recorderVersion` | `"v2"`, for posthog-js 1.115.0 and older |

`version: 2` adds `triggerGroups`, and current SDKs then ignore the single triggers. The session is recorded when any group
samples it in. Keep sending the version 1 keys for older SDKs.

```json
{"version": 2, "triggerGroups": [{
  "id": "g1", "name": "Checkout", "sampleRate": 0.5, "minDurationMs": 5000,
  "conditions": {
    "matchType": "any",
    "events": [{"name": "purchase", "properties": [{"key": "plan", "type": "person", "operator": "exact", "value": "pro"}]}],
    "urls": [{"url": "/checkout", "matching": "regex"}],
    "flag": "flag-key",
    "properties": []
  }
}]}
```

- `sampleRate` is a **number** here, 0 to 1. `minDurationMs` is 0 to 30000. `flag` has the shapes of `linkedFlag`.
- A group without events, urls and flag is active from the start of the session. `matchType` other than `any` works as `all`.
- `events` must be a list of objects or absent; turn a plain name into `{"name": …}`. The SDK **throws** on another type,
  and on a group whose `conditions` is not an object. Leave such groups out.
- **If groups were left out and none remains, send `sessionRecording: false`.** With an empty `triggerGroups` the SDK uses the
  version 1 keys, and when those are empty it records every session. PostHog does send an empty list when the project's own
  list is empty.

Source: `posthog/models/remote_config.py` (`_build_session_recording_config`),
`posthog/api/team/session_recording_settings.py`, `packages/browser/src/extensions/replay/session-recording.ts`,
`packages/browser-common/src/types/remote-config.ts`. Read, not run.

The same object, minus the internal keys, is merged into `/flags/?config=true` responses for older SDKs.

## `GET /array/<token>/config.js`

`application/javascript`. Defines `window._POSTHOG_REMOTE_CONFIG[<token>] = {config, siteApps}`. Requested only when
`opt_in_site_apps` is on.

## Scripts

| URL | When |
|---|---|
| `/static/array.js` | HTML snippet. Older snippets use it directly |
| `/array/<token>/array.js` | Newer snippet on hosts that offer it. **UNVERIFIED** which snippet versions; check `rust/hypercache-server`'s 404 rule against the snippet in the app |
| `/static/<name>.js?v=<version>` | Lazy scripts, default |
| `/static/<version>/<name>.js` | With `strict_script_versioning` or `require_subresource_integrity` |

Names in 1.467.5: `lazy-recorder` (the one that replay loads), `posthog-recorder`, `recorder`, `recorder-v2`, `surveys`,
`exception-autocapture`, `web-vitals` and its variants, `dead-clicks-autocapture`, `tracing-headers`, `toolbar`,
`product-tours`, `conversations`, `logs`, `network-metrics`, `web-experiments`, `customizations.full`,
`crisp-chat-integration`, `intercom-integration`. All are published in the MIT npm package under `posthog-js/dist/`,
so the server can serve them from there. The toolbar is not; it is part of the server repository.

- Script tags use `crossorigin="anonymous"`, so **the response needs `Access-Control-Allow-Origin`**. Without it the
  script fails to load even though the status is 200.
- `v` is the version of the SDK that asks. Serving one recent build for every version mostly works, because PostHog
  does that, but serving the matching version is safer.
- `Content-Type: application/javascript`. PostHog lets browsers cache these for a limited time.
- npm users bundle the main library, but still load the recorder from `/static/` unless they import it.

## `GET /api/surveys/?token=<token>` (v2)

`{"surveys": [...]}` with `id, name, type, linked_flag_key, targeting_flag_key, internal_targeting_flag_key, questions,
conditions, appearance, start_date, end_date, current_iteration, current_iteration_start_date, schedule,
enable_partial_responses, translations`. An unknown token gets 200 `{"surveys": []}`. No token: 401
`Token not provided`. In v1 always answer the empty list.

## `GET /api/early_access_features/?token=<token>&stage=beta` (v2)

`stage` may repeat and defaults to `beta`. `{"earlyAccessFeatures": [{id, name, description, stage, documentationUrl,
imageUrl, flagKey, payload, assignee}]}`. Missing or unknown token: 401 JSON
`{"type":"authentication_error","code":"missing_api_key" or "invalid_api_key","detail":…,"attr":null}`.

Enrolling is only an event: `$feature_enrollment_update` with `$feature_flag`, `$feature_enrollment` and
`$set: {"$feature_enrollment/<flag key>": true}`. The flag then matches on that person property.

## `GET /api/web_experiments/?token=<token>` (v2)

`{"experiments": [{id, name, created_at, feature_flag_key, variants}]}`. Same 401 bodies. Off by default in the SDK.

## Toolbar (v2)

Started when the page URL has `#__posthog=<json>` (old form `#state=`). Loads
`/static/toolbar.js?v=<version>&t=<bucket>`, with `t` changing every 5 minutes, then signs in through
`/toolbar_oauth/*` (`posthog/urls.py`) and calls private app APIs. It is tied to the app rather than to the SDK, so
treat it as a feature of its own.
