# Logs and traces

Takes logs and traces in the format of OpenTelemetry (OTLP), as PostHog does. The code is in
`crates/logs`.

## Set-up

Point an exporter for OTLP over HTTP here, with the project token:

    OTEL_EXPORTER_OTLP_ENDPOINT=https://analytics.example.com/i
    OTEL_EXPORTER_OTLP_HEADERS=Authorization=Bearer phc_...
    OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf

| | |
|---|---|
| Paths | `/i/v1/logs`, `/i/v1/traces`, and the same without `/i` |
| Token | `Authorization: Bearer <token>` or `?token=` |
| Body | Protobuf or JSON, plain or gzip |

gRPC is not supported: use HTTP, or a collector between.

The attribute `service.name` of the resource names the service. A log belongs to a person if one
of its attributes, such as `posthogDistinctId` or `distinct_id`, has an id of the person, and to a
session with `sessionId` and the like. More names can be set under Logs, Settings.

## What happens to an upload

It is on the disk log before the answer, so nothing that was accepted is lost. A batch that is
processed again after a crash or a power cut stores only what is missing. Just the numbers by which
the suggestions in filters are sorted can be too high then. A client that got no answer
sends the same upload again, and so does the gate in front after a crash. Such a repeat within 6
hours is left out, here and in the mirror. It is known by its content: the bytes after unpacking,
the project and the kind. Two equal lines in one upload stay two.

An upload is only taken for a repeat if something in it cannot be there twice: the id of a span,
or a time finer than a second. If all its lines have no time, or whole seconds, nothing tells a
repeat from another equal line. The SDKs of OpenTelemetry send finer times, and spans always have
an id, so this is only for programs that write uploads themselves. Then both are stored, since a line too many is better than one
too few. Clients that repeat with other bytes, such as in another order, also give two.

A time that is older than 24 hours, or more than a day ahead, is replaced by the time of arrival.
The attribute `posthog.original_timestamp` then keeps the first one.

## Limits

| | |
|---|---|
| Kept for | 14 days, from 1 to 3650, for logs and traces apart. A change is for what arrives from then on |
| Per day | No limit, or the MB that you set for the project. More gets 429 until midnight UTC |
| While ClickHouse is away | A fifth of `LOG_MAX_BYTES`, 4 GiB. Then intake answers 503 |

## Queries

The pages filter by time, level, service, text and attributes. In the SQL editor there are the
tables `logs` and `trace_spans`:

```sql
SELECT service_name, count() AS errors
FROM logs
WHERE severity_text = 'error' AND timestamp > now() - INTERVAL 1 DAY
  AND toInt(attributes['http.status']) >= 500
GROUP BY service_name ORDER BY errors DESC
```

A name with dots needs the brackets. Attributes are text, and NULL if one is missing.
Only the column of the table itself knows that: `a['x']` of a subquery and `attributes[body]` give an
empty text instead.
As in PostHog, an API key with `query:read` can read logs and spans by SQL without `logs:read`.

## Columns, patterns and CSV

**Columns** shows attributes next to the message. **Patterns** groups logs that say the same with
other numbers, ids and times in them. From 10,000 logs on it looks at a part, and the numbers are
estimates. **CSV** saves up to 10,000 logs, the latest first.

## Drop rules

A rule under Logs, Configuration, Drop rules leaves out logs before they are stored: by attribute, by text, a part
of one level, or all over a number per second. What is left out cannot be brought back, and still
counts for the daily limit. The first rule that fits decides, and limits count what is left. Logs
of the same trace are kept or left out together. The API (`logs/sampling_rules`) takes all that
PostHog's rules can do, also for spans, and `migrate copy` brings those.

A rule can have 100 regular expressions and 100,000 bytes, and all rules of a project that are on
together can take 32 MB of memory, about 500 usual expressions. The API refuses more. A stored rule
that is over it, or cannot be read, does nothing, and nor do those after it: it could have kept
what they drop. So more is stored, never less. The log of the server says so, and `migrate copy` names them.

The mirror sends everything to the old instance, which has its own rules. `migrate verify --logs`
warns about logs that it kept and this instance left out.

## Alerts

**Alert** on the logs page counts what matches the current filters in the last 5 minutes to a
day, and fires above or below a number. It makes an insight with the query and an alert on it,
so e-mail, webhooks, snoozing and quiet times work as for other alerts. It tells once, when it
starts to fire. The query can be changed
like that of any insight.

## Differences from PostHog

- An alert is checked every 2 or 15 minutes, or every hour, and does not tell when it ends. Those
  that are copied can ask for "3 of the last 5 checks", new ones cannot. None fires for each
  service by itself.

- `trace_id` and `span_id` in SQL are upper-case hex, and not Base64.
- The message of the status of a span is kept.
- Not there: metrics, intakes for Datadog, Vercel and Firehose, signed uploads, rules for
  retention by service, metrics from logs, and comparing the patterns of two times.
- `customColumns` in the API takes names of attributes and paths in the body, no expressions.
- Without a trace, a sampling rule chooses by the id of the row, and PostHog by chance.
- A saved view that joins filters with "or" can be used by the API, but the page does not open it.

How to bring logs from PostHog: [migration.md](migration.md).
