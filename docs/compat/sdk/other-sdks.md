# Other official SDKs

Read from the default branch of each public repository on 2026-12-22. Not executed: treat the details as read from
source, and confirm against the SDK's `sdk_compliance_adapter` before relying on them.

| SDK | Version, commit | Capture | Flags | Local evaluation | Replay | Config |
|---|---|---|---|---|---|---|
| iOS | 4.7.0 `77dd10d9` | v1, gzip | `/flags/?v=2` | no | `/s/`, gzip | `/array/<token>/config` |
| Android | 4.5.0 `80c9122b` | v1, gzip | `/flags/?v=2` | server artifact: `/api/feature_flag/local_evaluation/?token=&send_cohorts`, ETag | `/s/` | `/array/<token>/config` |
| Flutter | 6.7.0 `8d7de6fa` | v1; mobile through the native SDKs, web through posthog-js | `/flags/?v=2&config=true` | no | through native | through native |
| React Native | 5.6.0 | v1, gzip; `/batch/` before 5.0.0 | `/flags/?v=2&config=true` | no | through native, `/s/` | `/array/<token>/config` |
| Go | 2.24.0 `cede0bd9` | v1; gzip, zstd, deflate or brotli | `/flags/?v=2` | `/flags/definitions` | no | no |
| Rust | 1.23.0 `1910ce7d` | v1 | `/flags/?v=2` | `/flags/definitions/` | optional `/s/` | optional |
| Ruby | 3.51.2 `ecf1c271` | `/batch/`, gzip | `/flags/?v=2` | `/flags/definitions` | no | no |
| PHP | 4.33.2 `1c7e5a73` | `/batch/`, gzip | `/flags/?v=2` | `/flags/definitions?send_cohorts&token=` | no | no |
| .NET | 2.34.1 `a06e12b3` | `/batch` and `/capture`, no slash | `/flags/?v=2` | `/flags/definitions` | no | no |
| Elixir | 2.29.1 `5c5395ba` | `/batch`, no slash | `/flags?v=2`, no slash | `/flags/definitions` | no | no |
| Java (old) | 1.2.0 `dcf8fd85` | `/batch`, no slash | `/decide/?v=3` | no | no | no |

React Native is from the posthog-js commit in [README.md](README.md).

Points to respect:

- **The slash varies.** Serve both forms; do not redirect.
- **Java** reads `featureFlags` and `featureFlagPayloads` from `/decide/?v=3` and fails when either key is missing.
  Values are sent back as strings. It is replaced by the server artifact in the Android repository, but still installed.
- **Ruby** parses the response of `/batch/` as JSON and reads `error` from it, so answer with a JSON object. It retries
  408, 429, 5xx and network errors, up to 10 times, and honours
  `Retry-After`.
- **PHP** treats only status 200 as success. It sends in the web request of the host app and gives up quickly, so
  capture must answer fast.
- **Java** retries everything except 2xx and 4xx. 429 therefore loses data.
- **iOS, Android, Flutter and React Native** use the v1 rules in [client-behaviour.md](client-behaviour.md) and keep their queues on
  disk. Events can arrive days late, and must keep their original timestamp.
- Mobile replay sends `$snapshot_source: "mobile"` with wireframe or screenshot items rather than a DOM.
