# AI observability and MCP

Code: `crates/ai`, `crates/capture/src/ai.rs`, `web/src/features/ai`.

## Events
PostHog's names: `$ai_generation`, `$ai_embedding`, `$ai_span`, `$ai_trace`, `$ai_metric`, `$ai_feedback`. They are
in the `events` table like all others. Migration `clickhouse/0006_ai.sql` adds columns for what lists of traces
need, so that they do not read prompts and answers.

| Address | From |
|---|---|
| `/batch`, `/i/v0/e` and the others, `/i/v1/ai/events` | SDKs |
| `/i/v0/ai/batch` | the same as `/batch`, only AI events, up to 12 MB each |
| `/i/v0/ai` | one event as a form, with its properties as a part of their own |
| `/i/v0/ai/otel`, `/i/v0/ai/otel/v1/traces` | OpenTelemetry, protobuf or JSON |

An AI event that is refused becomes an ingestion warning of the project (`event_too_big`, `ai_event_refused`), with
the reason: capture puts a notice into the log, since it works without the databases (`CapturedEvent::refused`).
Only requests without a readable project token leave no trace there. Only distinct ids of over 200
characters are cut, as everywhere.

Spans become events when they arrive (`otel.rs`). It knows the `gen_ai` names, the Vercel AI SDK, Traceloop and
Pydantic AI. A span that is sent twice is stored once.

## Queries
`TracesQuery`, `TraceQuery` and `SessionQuery` (`crates/query/src/traces.rs`) answer like PostHog's, for saved
insights, dashboards and assistants. Migration `clickhouse/0006_ai_properties.sql` adds columns for the properties
that they filter by. Our own pages use `/ai/...` (`traces.rs`), which leaves out prompts and answers.

## Costs
Ingestion adds the cost (`enrich.rs`, `cost.rs`), in PostHog's properties. A cost that the client sends stays. So
do prices in `$ai_input_token_price` and `$ai_output_token_price`. All others come from `crates/ai/src/prices.json`,
in US dollars per token, one model per line. To change a price, change the file. It applies to events from then on.

The results are those of PostHog, checked with its own code on what the SDKs send. That includes one that is too high:
OpenTelemetry libraries for Claude count the cache in the input tokens, and its price is added on top. The spans of
Anthropic's own SDK are read right.

A model that is not in the table is matched by the longest name in it that is a part: `gpt-4o-2024-08-06` is a
`gpt-4o`. A model without a match has no cost, and the page says how many calls that are.

## Prompts
`/api/projects/<id>/llm_prompts/`, with PostHog's paths and scopes (`llm_prompt`). A change is a new version. Labels
such as `production` name one. `@@@prompt:name=tone|label=production@@@` or
`|version=3@@@` in a text puts another prompt there when a program fetches it (`references.rs`). `resolve=false`
leaves the tag, and so does the endpoint of the editor. A prompt that is contained in another cannot contain others,
and neither it nor its label can go away as long as the newest version of a prompt, or one with a label, needs it.

## MCP server
`/mcp`, streamable HTTP without sessions, with a personal API key as `Authorization: Bearer`. A tool is a request to
our own API with that key (`mcp.rs`), so rights and scopes are those of the endpoint. The list of tools has only
those that the key has a scope for. Cookies do not count.

Names and arguments are those of PostHog's own server where it has the same tool, so `query-trends` takes the fields
of a `TrendsQuery` as its arguments, and `event-definition-update` the name of the event. There are no sessions, so
there is no `switch-project`: each tool has a `project_id`, which can be left out if the key sees one project only.
Tools of ours: `query-run`, `query-llm-event`, `event-definitions-list`, `properties-list`.

To add a tool, add it to `TOOLS` in `mcp/tools.rs`: name, scope, method, path, description and arguments.

## Not there
- Evaluations: judging answers by rules or by a model, and the pages for their results
- Datasets: saved questions and answers to try a prompt with
- Clusters: groups of similar traces, and summaries of traces by a model
- Playground: trying a prompt with a model in the browser
- Storing pictures apart from their event. The SDKs leave them out by themselves
