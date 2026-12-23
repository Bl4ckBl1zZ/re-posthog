# What SDKs for phones send

Requests with recordings as the SDKs of PostHog send them, without a phone. All data is made up. `crates/capture/tests/mobile.rs`
and `tests/e2e/specs/mobile.spec.ts` use them. They replace the token, and the browser test also the times (1 January 2026, 00:00 UTC).

| File | From | How it was made |
|---|---|---|
| `android.json`, first request | posthog-android 4.5.0, core 7.5.0 | `Android.java` runs the published core (`com.posthog:posthog:7.5.0`) and saves what it sends. The records are made of its own classes, in the order of `PostHogReplayIntegration.kt` |
| `android.json`, second request | posthog_flutter 6.7.0 on Android | The same, as in `SnapshotSender.kt` |
| `ios.json` | posthog-ios 4.7.0 | Written by hand. The request is that of its own test (`PostHogTests/Resources/session-replay-request.json`), the records are as in `PostHogReplayIntegration.swift` and the plugins next to it |

React Native has no format of its own: `@posthog/react-native-plugin` 3.1.0 starts posthog-android and posthog-ios.
All of these are under the MIT licence, © PostHog. None of their code is here.

To make `android.json` again: JDK 21 and, in one directory, the jars of `posthog` 7.5.0, `kotlin-stdlib` 2.1.21, `gson` 2.10.1,
`okhttp` 4.12.0 and `okio-jvm` 3.11.0 from Maven Central. Then `java -cp '<directory>/*' Android.java android.json`.
