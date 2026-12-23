# AI observability and MCP

Code: `crates/ai`, `crates/capture/src/ai.rs`, `web/src/features/ai`.

## Events
PostHog's names: `$ai_generation`, `$ai_embedding`, `$ai_span`, `$ai_trace`, `$ai_metric`, `$ai_feedback`. They are
in the `events` table like all others. Migration `clickhouse/0006_ai.sql` adds columns for what lists of traces
need, so that they do not read prompts and answers.

| Address | From |
|---|---|
| `/batch`, `/i/v0/e` and the others, `/i/v1/ai/events` | SDKs |
| `/i/v0/ai/batch` | the same as `/batch`, only AI events, up to 8 MB each |
| `/i/v0/ai` | one event as a form, with its properties as a part of their own |
| `/i/v0/ai/otel`, `/i/v0/ai/otel/v1/traces` | OpenTelemetry, protobuf or JSON |

Spans become events when they arrive (`otel.rs`). It knows the `gen_ai` names, the Vercel AI SDK, Traceloop and
Pydantic AI. A span that is sent twice is stored once.

## Costs
Ingestion adds the cost (`enrich.rs`, `cost.rs`), in PostHog's properties. A cost that the client sends stays. So
do prices in `$ai_input_token_price` and `$ai_output_token_price`. All others come from `crates/ai/src/prices.json`,
in US dollars per token, one model per line. To change a price, change the file. It applies to events from then on.

A model that is not in the table is matched by the longest name in it that is a part: `gpt-4o-2024-08-06` is a
`gpt-4o`. A model without a match has no cost, and the page says how many calls that are.

## Prompts
`/api/projects/<id>/llm_prompts/`, with PostHog's paths and scopes (`llm_prompt`). A change is a new version. Labels
such as `production` name one. References from one prompt to another do not exist.

## MCP server
`/mcp`, streamable HTTP without sessions, with a personal API key as `Authorization: Bearer`. A tool is a request to
our own API with that key (`mcp.rs`), so rights and scopes are those of the endpoint. The list of tools has only
those that the key has a scope for. Cookies do not count.

To add a tool, add it to `TOOLS`: name, scope, method, path and fields.

## Not there
Evaluations, datasets, clusters, the playground and storing pictures apart from their event.
