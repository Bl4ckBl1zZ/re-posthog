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
`/mcp` is all that an assistant needs: it signs in with OAuth ([oauth.md](oauth.md)), or sends a personal API key as
`Authorization: Bearer`. A tool is a request to our own API with that token (`mcp/call.rs`), so rights and scopes are
those of the endpoint. Cookies do not count.

It speaks MCP 2026-07-28, where each message stands for itself (`mcp/protocol.rs`), and to clients that begin with
`initialize` 2025-11-25, 2025-06-18, 2025-03-26 and 2024-11-05. **Nothing is kept between two messages**, for neither.
So there is no `switch-project`. The project of a call is the first of these: its `project_id`, the one of the address,
the one chosen when the app was connected, the only one there is. Otherwise the error lists them.

| Address | |
|---|---|
| `/mcp` | About 30 tools that are used most, and `exec`, which finds, explains and calls all others |
| `?tools=all` | Every tool by its own name. Many assistants cannot take so many |
| `?tools=a,b` or `?features=flags,surveys` | Only these |
| `?readonly=true` | None that changes anything |
| `?project_id=1` | The project to use if a call names none |

Names and arguments are PostHog's where it has the same tool; [compat/mcp.md](compat/mcp.md) has all of them. Most
arguments come from the description of the API when the server starts (`mcp/catalogue.rs`), so a new field of an
endpoint is there by itself. What PostHog calls by another address is translated in `crates/api/src/compat`, which
steps in only where no endpoint answers. Some of these answers are not quite PostHog's:

| Tools | Here |
|---|---|
| `logs-alerts-…` | An alert on an insight that counts logs, the same as on the page of logs. Filters must all fit, without OR. Slack only by an incoming webhook, no PagerDuty |
| `reminder-…` | Once, daily, weekly or monthly, without an end or a cron expression |
| `experiment-metrics-recalculation-…` | Metrics are calculated when somebody asks, so every run is over at once, and an old run shows today's results |
| `experiment-create-from-prompt` | Cost and latency, no rate of passed evaluations |
| `experiment-setup-context` | Earlier experiments come without their results |
| `insight-trust-check` | Counts all events of the time of the insight instead of a sample. It does not look for mail addresses of the team |
| `events-retention-…` | Days in the database, and old events go every day instead of every month |
| `cdp-functions-invocations-create` | Says what would be sent. `mock_async_functions: false` sends it |
| `file-system-…` | The id of a thing is its type and its own id: `insight~AbC123` |

- **Dangerous tools** are marked as such. Of a client that can ask its user, the server wants a confirmation first
  (`input_required`). The sealed note in it counts for the same person, tool, project and arguments, for 10
  minutes and once: the number of an answered one is kept in `mcp_confirmations` until then.
- **A slow call** becomes a stream after 2 seconds, with progress. Closing it stops the query in ClickHouse. A change
  that has begun is finished.
- Roots, sampling, logging and HTTP+SSE are not there: they are deprecated.

To add a tool, add it to `MORE` in `mcp/more.rs`, or to `TOOLS` in `mcp/tools.rs` if it needs arguments of its own.

## Not there
- Evaluations: judging answers by rules or by a model, and the pages for their results
- Datasets: saved questions and answers to try a prompt with
- Clusters: groups of similar traces, and summaries of traces by a model
- Playground: trying a prompt with a model in the browser
- Storing pictures apart from their event. The SDKs leave them out by themselves
