# SDK fixtures

Requests that PostHog SDKs send, and the answers and events that PostHog's own server code makes of them. One case per
JSON file. The explanations are in [`docs/compat/sdk/`](../../docs/compat/sdk/README.md).

```
http/<endpoint>/*.json    requests to capture, replay, flags, config and the rest
flags/hash/*.json         rollout hash
flags/match/*.json        one property filter against one set of properties
flags/evaluate/*.json     whole flags
project.json              the project (flags, keys, config) behind http/flags, decide, flags-definitions, remote-config
schema.json               JSON Schema of a fixture
tools/                    how they were made
```

Check them all: `node fixtures/sdk/tools/validate.mjs` (Node 22.15 or newer, no dependencies).

## Fields

| Field | Meaning |
|---|---|
| `kind` | `http`, `flag_hash`, `property_match`, `flag_evaluation` |
| `origin` | `captured`: sent by a real SDK (`sdk` names it). `derived`: written by hand |
| `source` | Repository, path and commit that define the behaviour |
| `server_time` | Set your server clock to this before replaying `request` |
| `request.query`, `request.headers` | Decoded pairs, in order; lower-case names. `host`, `connection` and `content-length` are left out |
| `request.body_encoding`, `body` | `none`, `utf8`, or `base64` for binary bodies |
| `decoded_body`, `decode_error` | The body after all decoding, or why it cannot be decoded |
| `answered` | What our recorder answered, not PostHog. Present when nobody ran the reference, or when it was a deliberate error that explains the retry after it. **Never assert on it** |
| `input` | For the `flags/` kinds |
| `expected.origin` | `reference-executed`: PostHog's code gave this answer. `recorder`: the reference was not run for this request, so `expected` holds nothing else |
| `expected` | `status`, `headers` (without `date` and lengths) and `body` text; or `hash`, `match`, `error`, or the `v2`, `v4` and `legacy` response |
| `expected_events` | Every record the reference published: `data_type` (its queue), the event, and message `headers` |

## How to compare

- The client address is `127.0.0.1` unless the request has `X-Forwarded-For`.
- `<uuidv7>` stands for an id made by the server, `<… current UTC time of day>` for a value that depends on the clock.
- `requestId` and `evaluatedAt` in flag answers are zeroed. Flags and config keys are sorted: PostHog sends them in
  random order.
- `expected_events` shows PostHog's internal record. Compare its meaning (event, distinct_id, uuid, timestamp, ip,
  properties), not its layout. In v1 records the lifted fields (`session_id`, `process_person_profile`, …) are in
  `event.options`.
- `v2` is the response current SDKs need; `v4` and `legacy` are the other shapes. See `docs/compat/sdk/flags.md`.
- `flags/evaluate`: create a project with `input.flags`, `cohorts`, `cohort_memberships`, `group_type_mapping`,
  `stored_person`, `stored_groups` and `stored_hash_key_overrides`, then POST `input.request` with the project token and
  `input.headers` to `/flags/?v=2`. In `flags`, `evaluation_tags` are the flag's evaluation contexts.
- `http/flags` and its neighbours: the same with `project.json`. `parsed_request` is how PostHog read the body.
- `sink-*` cases: the log refuses events named `sink retry` (temporarily), `sink too big` and `sink reject` (for good).
  Make your storage do the same to replay them.
- Events with 1.0 or integers above 2^53 need a parser that keeps the number as written.
- 13 captured cases have only a recorder's answer: `array-config`, `surveys`, `early-access-features`. Django serves
  these, and we did not run Django.

## How the reference was run

- **Capture and replay**: PostHog's `capture` router in-process, with a sink that records instead of Kafka, and a fixed
  clock.
- **Flags**: PostHog's own `feature-flags` server over HTTP, with no change except a profiler that does nothing, against a throw-away Postgres and
  Redis. Every `flags/evaluate` case is a project of its own. Its flags go through the database and PostHog's production
  `build_flags_cache`, so left-out flags, cycles, missing dependencies, runtime and tag filters, `$group_key` and stored
  people are PostHog's behaviour, not that of a harness.
- `flags/hash` and `flags/match` call the function that the server uses.

Limits: `oracle/schema.sql` has only the columns that the server queries. The Rust cache builder was used; PostHog also has
a Python one, which its source says keeps a flag with unreadable filters where Rust drops it. The server then skips the flag
and reports an error (`feature_flag_list.rs:159`, `handler/flags.rs:475`). As the Python one writes the cache in production,
`errorsWhileComputingFlags` in `evaluate/operator-unknown` was corrected by hand from false to true. Running the generator again
would undo that.
In `flags-definitions` the status, headers, ETag and authentication are PostHog's, but the document itself is the one in
`project.json`, because Django builds it. Behavioural cohorts, encrypted payloads and timeouts (504) were not run.

Tokens such as `phc_fixture_project_token` and all people are made up. Some tokens have a meaning:
`phc_fixture_quota_events`, `phc_fixture_quota_recordings`, `phc_fixture_quota_exceptions` and `phc_fixture_quota_flags` are
over that quota.

## Making them again

1. **Reference oracle**: `tools/oracle/build.py` builds PostHog's MIT flags server and `sdk-oracle`, which wraps the
   capture router, single flag functions and the cache builder. The script explains the two small patches to the scratch
   copy. It takes a few minutes and one build slot. `flags_server.sh` starts and stops the server, with its own Postgres
   and Redis containers.
2. **Captures** (ports 21000 to 21013): `tools/capture/run_web.sh` runs posthog-js in headless Chromium;
   `node_runner.cjs` and `python_runner.py` run the server SDKs against `recorder.mjs`. Install in a scratch folder:
   `posthog-js@1.467.5 posthog-node@6.13.3 posthog-js-lite@4.14.8 posthog-js-old@npm:posthog-js@1.150.0
   posthog-node-old@npm:posthog-node@4.18.0`, and with pip `posthog==8.20.1 zstandard`, plus `posthog==3.25.0` in a second venv.
3. **Generate** (ports 21020 to 21022 and 21030 to 21032):
   `node generate.mjs --oracle "<command that runs sdk-oracle>" --flags-server "bash <…>/flags_server.sh <work dir>"
   [--captures a.jsonl b.jsonl ...]`. It starts and stops the server itself.
   Without `--captures` the stored captures are kept and only the expectations are redone.

New cases go in `tools/cases_capture.mjs` or `tools/cases_flags.mjs`: write the input only, the oracle fills in the rest.
`tools/capture/retry_probe.mjs` measures how often SDKs retry and what they lose; its results are in
`docs/compat/sdk/client-behaviour.md`. `tools/show.mjs`, `tools/show-flags.mjs` and `tools/capture/list.mjs` print short overviews.
