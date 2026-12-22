# v3: logs, traces, metrics and AI capture

Listed for planning. No fixtures yet. Source: `rust/capture-logs/src/{main,service,authorizer}.rs`,
`rust/capture-apm-metrics/src/main.rs`, `rust/capture/src/{ai_endpoint,otel/mod,router}.rs`.

## OpenTelemetry

| Method and path | Called by | Payload |
|---|---|---|
| POST `/i/v1/logs`, `/v1/logs` | posthog-js, React Native, iOS, Android, posthog-rails, any OTLP exporter | OTLP `ExportLogsServiceRequest` |
| POST `/i/v1/traces`, `/v1/traces` | posthog-python, core JS, any OTLP exporter | OTLP `ExportTraceServiceRequest` |
| POST `/i/v1/metrics`, `/v1/metrics` | posthog-js, posthog-python, any OTLP exporter | OTLP `ExportMetricsServiceRequest` |
| POST `/i/v1/prometheus/write`, `…/write/<token>` | Prometheus remote write | Snappy protobuf |
| POST `/i/v1/logs/datadog[/<token>][/api/v2/logs]` | Datadog agent | Datadog logs JSON |
| POST `/i/v1/logs/vercel[/<token>]` | Vercel log drains | Vercel JSON |

These paths have **no trailing-slash form**.

- **Auth:** `Authorization: Bearer <project token>`, else `?token=`. When the header is present but empty, the query is
  not tried. posthog-js and posthog-python metrics use the query; posthog-python traces use the header. Secret keys are
  refused.
- **Format:** the server ignores `Content-Type`. It tries protobuf, then OTLP JSON, then newline-separated OTLP JSON.
  SDKs send JSON; exporters usually send protobuf.
- **JSON tolerance:** 64-bit integers arrive as strings or numbers, `value: {}` means null, and histogram and exemplar
  fields may be missing.
- **Compression:** by `Content-Encoding`, and by gzip magic bytes even without the header.
- **Limits:** 2 MiB by default (`MAX_REQUEST_BODY_SIZE_BYTES`). posthog-python assumes 10 MiB and splits on 413. A
  separate limit on the size after expansion into rows also gives 413.
- **Success:** 200. Body `{}`, or empty protobuf when the request was `application/x-protobuf`.
- **Errors:** JSON `{"error": text}`: 400 for undecodable, 401 for token problems, 413 for size.
- **Logs:** `?backfill_days=N` allows old timestamps where the deployment permits it. Otherwise a timestamp too far
  back is replaced.
- **gRPC:** not needed by PostHog SDKs. **UNVERIFIED** for third-party exporters; `auth.rs` has a gRPC path.
- **CORS:** as capture v0.
- **Retries:** 408, 429, 5xx and network errors are retried, 413 splits the batch, and any other 4xx drops it. The
  OTLP specification only retries 429, 502, 503 and 504, so prefer 503 over 500.

Browser console logs are sent only when the remote config has `logs.captureConsoleLogs: true`.

## AI capture

| Method and path | Called by | Payload and auth |
|---|---|---|
| POST `/i/v1/ai/events` | node, python, Go, Rust, iOS, Android, Flutter | Same protocol, headers and response as [capture-v1.md](capture-v1.md). Only `$ai_*` events |
| POST `/i/v0/ai/batch` | Older AI SDKs, manual senders | Same as `/batch/`. Only `$ai_*` events, else 400 |
| POST `/i/v0/ai` | Senders with large inputs | `multipart/form-data`, Bearer token, optional gzip. First part `event` (JSON), optional `event.properties` |
| POST `/i/v0/ai/otel`, `/i/v0/ai/otel/v1/traces` | `@posthog/ai`, `posthog.ai.otel`, Go `otel`, any OTLP exporter | OTLP traces, protobuf or JSON, Bearer token only |

All have trailing-slash forms except `/i/v0/ai/otel/v1/traces`.

- Event names: `$ai_generation`, `$ai_trace`, `$ai_span`, `$ai_embedding`, `$ai_metric`, `$ai_feedback`. The server
  accepts any name starting with `$ai_`.
- `/i/v0/ai/otel`: 4 MiB, at most 1,000 spans and 100 AI spans per request. Spans that are not AI are ignored. Success
  is 200 `{}`. Refusals for quota are **400, not 429**, so exporters do not retry for ever.
- `/i/v0/ai`: 200 `{"accepted_parts": [...]}`; an empty list means the event was dropped. 25 MiB in total; the event with
  its properties at most 960 KiB. `event.properties` must not be sent when the event already contains properties.
- `/i/v1/ai/events`: an event that is too large is dropped alone. SDKs then resend it without its content.
- An `$ai_*` event sent to a normal capture endpoint is still accepted and routed to the AI queue. **In v1 it is enough
  to accept `/i/v1/ai/events` with the v1 handler**, or AI users lose data: a 404 there is not retried elsewhere.
