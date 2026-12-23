# Destinations and batch exports

Code: `crates/destinations`, `web/src/features/destinations`, tables in migrations 0013 and 0026.

## How an event gets out
1. The reader has a position of its own in the log (`Consumer::Destinations`). It reads only what
   ingestion has stored, so ingestion never waits for it.
2. It looks up the stored event with its person in ClickHouse and checks the filters. For each match
   it adds a row to `destination_deliveries`, then moves its position. The key is destination and
   event, so an event that is read twice makes one delivery.
3. A job for each destination sends what is due, 6 requests at a time.

- Events that ingestion dropped are not sent, nor are those of a historical migration.
- Events of a project that ingestion had set aside are looked for again by a job, for some hours.
- Tried again: no connection, 408, 425, 429 and 503, after 10 s, 1 min, 5 min, 30 min, 2 h and 6 h, or
  later if `Retry-After` says so.
- After a timeout, a connection that broke, another 5xx, or a stop of the server in the middle of a
  request, the message may have arrived. Webhooks and HTTP requests are still tried again: they have the
  header `webhook-id`, which stays the same, so the receiver can leave out the second one. Chat messages,
  mails and notifications are not, and are listed as failed. A person can send them again.
- Everything else fails at once.
- Switched off by itself: after 50 failed attempts in a row over at least an hour, or if its
  filters, template or secrets cannot be used any more. Events from then on are not sent. What waits
  is sent when it is switched on again.
- Deliveries are kept for 7 days, also those that wait.
- An event with millions of small values in its properties, those of its person or its groups is not
  sent, since it could end the server: as values it would need over 96 MB. Its delivery is `skipped` and
  says why, for each destination that wants events of its name; filters by property are not checked.
  An event of 12 MB, the most that is taken, is sent if its texts have some hundred characters each.

Private addresses are refused, see [configuration.md](configuration.md#requests-to-other-servers).
Redirects are not followed. E-mail needs `SMTP_URL`. Secrets are
encrypted, never shown again, and have to be entered again when the address changes to another server.

## Try it with your own account
No chat service (Slack, Discord, Teams, Mattermost, Telegram, ntfy) was ever tested with a real account.
Our tests send to a stand-in that we wrote from their public documentation, so a mistake in our reading
of it would not show. Batch exports were tested with SeaweedFS, not with Amazon S3 or others.

So try each destination once after a move: open it and press "Send a test". It sends a real message, with
the newest event of the last 7 days that matches the filters, or a made-up one, and shows what the other
side answered. Nothing has to be saved for that, and saved secrets are used. It also works while the
destination is switched off. For a batch export, "Test the connection" writes and deletes a small file.

## Events of error tracking
`$error_tracking_issue_created`, `$error_tracking_issue_reopened` and `$error_tracking_issue_spiking` come
from the server itself, through the job `destinations.internal_event` (`internal.rs`):
`{"team_id": 1, "uuid": "<v7>", "event": "...", "timestamp": "...", "distinct_id": "<issue id>", "properties": {}}`.
A job with the same uuid is sent once.

- Only destinations whose filters name such an event get it, not those for every event.
- An issue is announced as reopened when a new exception comes, and also when a person sets it to active.
  A change of many issues at once sends one message for each of them, as in PostHog.
- Exceptions with `historical_migration` and those copied from PostHog make issues, but are never announced.
- `person` is null, and `event.url` is the page of the issue.
- They are not in ClickHouse. `event_data` of the delivery has their data, and is deleted with it
  after 7 days.
- Events with these names from outside are left out, since anybody with the public token could send them.

## Filters
PostHog's format: `events`, `actions`, `properties`, `filter_test_accounts`. They work on properties of
events and persons (as of the event), the name and distinct id of an event, when a person was created,
and cohorts (as calculated last). Refused when saving: filters of type `hogql`, `element`, `group` and
`session`, and actions that look for an element of the page.

## Templates in the fields
A part of PostHog's language. Text in curly brackets is an expression: `{person.name}`. `\{` is a
bracket. A field that is only one expression keeps its type, such as a number or an object. Mistakes are
found when saving. Values that are missing are null, which is nothing in text.

- Values: `event` (`uuid`, `event`, `distinct_id`, `timestamp`, `properties`, `elements_chain`, `url`),
  `person` (`id`, `name`, `properties`, `url`), `groups.<type>` (`id`, `type`, `index`, `properties`, `url`),
  `project` (`id`, `url`), `source` (`name`, `url`).
- Fields: `a.b`, `a.$b`, `a['b c']`, `a?.b`. Lists start at 1; `[-1]` is the last.
- Constants: `'text'`, `f'text {1 + 1}'`, `12.5`, `true`, `null`, `[1, 2]`, `{'key': 1}`.
- Operators: `a ? b : c`, `??`, `and`, `or`, `not`, `==`, `!=`, `<`, `<=`, `>`, `>=`, `in`, `not in`, `like`,
  `ilike`, `+`, `-`, `*`, `/`, `%`. `+` adds numbers; join text with `concat` or `f''`.
- Functions: `FUNCTIONS` in `template.rs`, named as in PostHog.

Not there: programs in Hog, with statements, `fetch` or lambdas, and Liquid templates. In messages to
chat services, values are escaped, so that an event cannot mention everybody.

## Batch exports
One file in S3 for each hour or day in UTC: `<folder>/2026/12/22/13/<from>--<to>.parquet`, or
`.jsonl.gz`. Parquet of more than about 500,000 events is in several files, with `.part-2.parquet`
and so on. An event is in the file of the time when it was received. JSON columns are text.

- A file is written once ingestion has stored everything that was received in its time. Events that
  were set aside because their project kept failing can be missing: export that day again.
- Writing it again replaces it. An event that was sent to us twice, minutes apart, can be in there
  twice, with one uuid. The number of events in the list of runs can then be a little too high.
- A run is tried 8 times. After 5 runs in a row that failed, the export is switched off. Switched on
  again, it writes the files that are missing.
- Events copied from another instance are left out.
- A run that fails or is stopped removes what it has uploaded. A server that is killed cannot do that:
  give the bucket a lifecycle rule that aborts multipart uploads that are not finished after a day.
- Files from before a change of the format or the folder stay where they are.
