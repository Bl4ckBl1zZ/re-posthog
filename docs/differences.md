# Differences from PostHog

What is different or missing here, compared with a self-hosted PostHog. Checked against the code on
2026-12-23. More detail is in the pages that are named.

To add one, add a row: what, why, what a user notices, what to do instead (`-`: nothing). Delete a row
when it is solved. No row for what works as in PostHog.

## You will notice

### Data and queries

| What | Why | You notice | Instead |
|---|---|---|---|
| Heatmap data is not stored | No page shows it | A warning `heatmap_not_stored` under "Ingestion warnings"; other events are fine | Turn heatmaps off in the SDK |
| Events are not changed when they arrive: no transformations, plugins or apps. Only the place of the address is added | Not built | Events arrive as the SDK sent them, with what a transformation would have removed | Change or drop them in `before_send` of the SDK |
| The place of an address needs a file (`GEOIP_DATABASE`) | Its licence | No countries and no world map without it | Set it, see [configuration.md](configuration.md) |
| SQL has no `system.*`, `query_log`, `log_entries`, `heatmaps` and warehouse tables | They belong to parts that do not exist, or could show more than the project | An error with the position | `events`, `persons`, `sessions`, `groups`, `cohort_people`, `logs`, `trace_spans` |
| SQL functions that do not exist: `matchesInsight`, `embedText`, `languageCodeToName`, `explainCSPReport`, `tumble`, `hop`, edit distances, `geo*`, `h3*`, `bitmap*`; also `{% %}` templates, `$virt_revenue` and `$virt_mrr` | Not built, or they ignore the time limit | An error that names the function | [hogql.md](hogql.md#differences-from-posthog) |
| A subquery in SQL cannot use columns of the query around it | Not built | An error | A join |
| Exchange rates from 2025 on are others: ECB each working day, and U.S. Treasury each quarter for rare currencies. They end with the day of the release | PostHog pays a service, and a server here never downloads anything | Converted sums differ a little, for rare currencies more. The page says up to which day there are rates | Update to a newer version, [insights.md](insights.md#currencies) |
| Insights cannot use tables of a data warehouse | No data warehouse | Such a series is an error | Send the data as events |
| Two queries run at the same time, each with up to 60 s. Only one of them may read all of the JSON, see the next row | Made for a small server | A large dashboard fills up tile by tile, and a second long query says that it waits | Results are kept for some minutes, so the next person waits less |
| Filters on some `$` properties read all of the JSON: `$set`, `$insert_id`, `$device_id`, `$pageview_id`, `$groups`, stack traces, texts of AI and settings of the SDK. The full list is `LEFT_OUT` in `crates/query/src/hogql/schema.rs` | Nobody filters by most of them, and a copy would need much disk | The results are the same, but months of events take minutes, with up to 180 s | A property of your own, or a shorter time |
| Retention by hour shows every hour when summer time ends | PostHog counts the hours by the local clock and leaves out the last one | One row more than PostHog for a period with that night | - |
| Retention in 24-hour windows with a breakdown is empty if nobody begins | PostHog takes 1970 as the beginning of everyone else | No tables of zeros | - |
| Retention in 24-hour windows with a limited breakdown shows the largest groups by the people who begin | PostHog also counts people who never begin, so it may hide a larger group under "Other" | Other browsers can have a line of their own than in PostHog. The numbers of each are the same | - |

### Products

| What | Why | You notice | Instead |
|---|---|---|---|
| Subscriptions send tables and no pictures | There is no browser on the server | Mails and messages with numbers and a link | Open the link, or download a PNG in the insight |
| Destinations: webhook, HTTP request, Slack, Discord, Teams, Mattermost, Telegram, ntfy and e-mail | Others need their own logins and programs | No ready template for CRMs, ads or data stores | "HTTP request" with a template |
| No Hog programs in destinations, and no filters by SQL, group, session or element | Not built | An error when saving; copied ones are left out and listed | Filter by event or person, and compute in the receiver |
| Batch exports go to S3 and the like only | Not built | No BigQuery, Snowflake, Postgres or Redshift | Load the files from S3 there |
| Alerts tell by e-mail, Slack, Discord, Teams and webhook, and not when one ends | Not built | No message "back to normal" | - |
| Metrics of old experiments count in another way after a move. Funnels are measured against everybody exposed and not against the first step; trends count all events of a person after the first exposure and not those that carried the variant. The time window of an old funnel goes, its order stays | PostHog calculates the old forms no more, and converts them in the same way | Other numbers than PostHog showed before, with a note at each metric. Some cannot be converted and have no numbers | [migration.md](migration.md#metrics-of-old-experiments) |
| Experiments: no breakdown of metrics and no quantile metrics | Not built | An error when saving | One metric for each value, with a filter |
| Surveys: no summaries of answers by AI | Not built | They are missing in the results | Export the answers as CSV |
| Large symbols of iOS, macOS and native code need more memory than the app has by default | They are read in the container of the app, in at most 60 % of its memory | "The symbols cannot be read, or there is too little memory for them" at the frames | A larger `APP_MEMORY`, see [operations.md](operations.md) |
| Names of C++ functions in frames without symbols | They stay as they came, such as `_ZN4shop4cartEv`. Names from uploaded symbols and those of Rust are readable | The name of the frame | Reading a short name that is made for it can take days, and anybody can send one |
| Very large exceptions | At most 100 exceptions and 2,000 frames of an event are kept, and an event is stored with at most 64 KB and 20 times the size it had, or 8 MB. One that takes more than 1.5 s of a processor is stored as it came, without an issue | `$cymbal_errors` of the event | Small events could otherwise take all memory or time of the server |
| No bundles of Java and Kotlin sources | Not built | Class, method and line are readable with the ProGuard mapping, but no lines of code are next to them | - |
| `posthog-cli login` does not work | It needs a login page for programs, which is not built | The browser shows "not found" | Set `POSTHOG_CLI_HOST`, `POSTHOG_CLI_PROJECT_ID` and `POSTHOG_CLI_API_KEY` |
| Issues are assigned to people, not to roles | There are no roles, see Accounts | - | A tag for each group, by a rule |
| Tags of issues have no colours, and none are given by an AI question | Simple | Rules for tags look at properties only | - |
| Rules for tags look at each exception | PostHog looks at new issues, and once a day at the others | An issue gets its tag earlier | - |
| Issues have no links to tickets elsewhere and no summaries by AI | Not built | They are missing on the issue | A destination on "issue created" |
| Recordings: no comments and no summaries by AI | Not built | They are missing in the player | Playlists |
| Recordings show no pictures and fonts from other servers until somebody turns them on | Those servers would see who watches | Empty places where a page had pictures of its own server | The button "Load pictures and fonts from other servers" in the player; the browser remembers it |
| AI observability: no evaluations, data sets, clusters or playground | Not built | Those pages do not exist | [ai.md](ai.md) |
| Web analytics has no saved filters | Not built | They are missing on the page | A bookmark: the address has the filters |
| Widgets on dashboards for metrics, notebooks, support tickets and canvas apps show no content | Those products do not exist here | The name of the widget and that it cannot be shown. Its settings are kept | - |
| A widget with a setting that does not exist here shows no list. Such are the error status `archived` and `pending_release`, issues of a role, experiments with frozen exposure, and some parts of saved recording filters | A list without its filter would be wrong | The widget names the setting | "Edit settings" can remove it |
| A widget whose saved filter or view does not exist says so. That includes all saved views of logs after a move, which are not copied | PostHog then shows everything, and nobody notices | No list | Open the page of the product |

### Accounts

| What | Why | You notice | Instead |
|---|---|---|---|
| Login with address, password and second factor only: no SSO, SAML, Google, GitHub or passkeys | Not built | Who only used SSO has no password here. `migrate check` counts them for each provider and lists their ids. The links to the providers are copied for later | With mail each of them uses "Forgot password?". Without mail an admin makes a link at "Members and invites", or `analytics reset-password <email>` prints one on the server |
| Nobody joins by themselves with an address of a domain, and a domain cannot be made to use SSO | It needs SSO | `migrate check` stops if a domain must use SSO, since here a password would be enough | An invite |
| Access by organisation role and private projects only: no roles, and no rights per dashboard, flag or property | Simple, see [architecture.md](architecture.md#projects-and-environments) | `migrate check` stops if such rules are in use, since access would widen | A private project |
| An API key cannot invite, change members, make a project public or change the rule for second factors | A stolen key should not give access to people | 403 | Do it in the app |
| Rights of members count always: create projects, invite, use personal API keys, see each other; also public links and allowed domains | PostHog looks at most of them only with a licence | A switch without effect there can have one after the move. `migrate check` lists the API keys that are then refused; flags in server SDKs go on | "What members may do" in the settings of the organisation |
| Allowed domains are a list, and nobody checks that a domain is yours | There is no sign-in that depends on it | People with another address lose access at once | - |
| Members who may not see each other still see who is listed in a private project with them, but not who has access as an admin or because a project is open | Simple | A shorter list than in PostHog | - |
| No "read-only MCP" | What MCP may do depends on its key | `migrate check` stops if it was on | A key with scopes that only read |
| Sessions end after 14 days without use, and after 90 days in any case | One rule for all | `migrate check` warns if an organisation had a shorter time | - |

## Rarely matters

| What | Why | You notice | Instead |
|---|---|---|---|
| Tables of web analytics about pages, devices, countries and goals count by the time of the event | Much faster than the time of the session | Other numbers only for sessions that are open when a period ends | [hogql.md](hogql.md#web-analytics) |
| Bots are known by their user agent only | PostHog also knows networks of crawlers and rules of the project | Some bots count as people | A property filter |
| Some addresses of PostHog's REST API do not exist, such as `?format=csv`, `persons/funnel/` and a key in the address | Rarely used, or not safe | 404, or 401 for the key | [rest-api.md](compat/rest-api.md) |
| `event_retention_months` is not taken over | Its default would delete events that nobody chose to delete | Events stay | `event_retention_days` |
| Text from JSON has its escapes resolved | A user wants the text | `a"b` where PostHog shows `a\"b` | - |
| `raw_events`, `raw_sessions` and the like are the tables without `raw_`; a recording is one row | No wrong double counting | `Merge` functions fail, except `argMinMerge` of `first_url` and `snapshot_source` | The column alone |
| `person_distinct_ids` in SQL has only ids with an event, and `person` of a recording is found through events | Which id belongs to whom is stored in Postgres, SQL reads ClickHouse | An id that was only added by `alias` is missing; a recording without events has no person | The API `persons/` has all ids |
| `modifiers` and `samplingFactor` are ignored | Not needed for speed | Exact numbers where PostHog estimates | - |
| With smoothing, the values of a breakdown that get a line of their own are chosen before the averages are rounded down | Exact rounding would need one more step over all values | Only if averages are small: a value with 1.9 on each of three days (shown as 1, 1, 1) comes before one with 1, 2, 2 | A higher limit of values |
| A wrong date in a filter is an error | PostHog takes the current time, and nobody sees it | An error | Correct the date |
| Sessions are looked for up to 3 days around the range | Speed | A "session" that lasted for weeks is cut | - |
| `actionId`, `actionSteps` and `source` do not work in an `EventsQuery` | Not used by our pages | An error from the API | `matchesAction` in `where` |
| Funnels have no correlation analysis | Not built | No list of the events and properties that go with converting or not | Break the funnel down by a property, or open the paths of those who got lost |
| Persons behind stickiness are those of one series; paths of funnels do not name recordings | Not built | A shorter list, no link to a recording | Open the person |
| Column names that you did not choose are written as in your SQL | Clearer | Another title in a CSV file | Use `AS` |
| `person.id` in SQL keeps people without a profile apart | PostHog gives them all the same empty id, so it counts them as one person | `count(DISTINCT person.id)` is larger here, and groups by `person.id` have no large one for all of them. `person_id` counts the same in both | - |
| `created_at` of a person has milliseconds | PostHog cuts them | Differences below a second | - |
| A batch with an event that is too large keeps all others | PostHog loses those after it | 413, but the rest is stored | Send smaller events |
| Only negative criteria are allowed in a cohort; persons without a profile are never members; a new criterion cannot name a deleted cohort or action, or have a number above 1e308 | Clearer | Other members than PostHog in such cohorts, or an error when saving. PostHog saves the number and then never calculates the cohort | [cohorts.md](cohorts.md) |
| Flags whose conditions are in version 2 have no answer | PostHog still tries that format out | The flag is missing for SDKs, which keep the last value | Save it in the usual form |
| A flag belongs to one environment | As for SDKs of PostHog, but its list shows them together | After a move the flag is only there | Make it in the other one too |
| `$ai_` costs come from a price list in the program | No download | New models have no cost until an update | Send `$ai_input_token_price` |
| The MCP server has no sessions, so no `switch-project` | Simpler | Each tool takes a `project_id` | - |
| Logs come by OTLP over HTTP only: no intakes for Datadog, Vercel and Firehose, no gRPC and no signed uploads | Not built | 404 at those addresses | A collector of OpenTelemetry between, [logs.md](logs.md) |
| Alerts on logs are alerts on an insight that counts them, checked every 2 or 15 minutes. PostHog's are not copied | One kind of alerts | No "3 of the last 5 checks" | "Alert" on the logs page |
| Logs are kept as long as the project says: no rules for single services, and no metrics from logs | Not built | `migrate check` names such rules | Leave out what is not needed with a sampling rule |
| Columns of your own in the list of logs are attributes only, and in the API also paths in the body; no expressions | The SQL editor does the rest | An error from the API | [hogql.md](hogql.md) |
| `trace_id` and `span_id` of logs in SQL are upper-case hex, and not Base64 | The same as on the pages | Copied queries with such an id find nothing | Write the id in hex |
| Patterns of logs are made when somebody looks, and two times cannot be compared | Not built | From 10,000 logs on the numbers are estimates | - |
| A sampling rule chooses by the id of the row if a log has no trace | PostHog chooses by chance | While both run, they keep different logs, and `migrate verify --logs` warns | - |

## Not built

Whole products. Nothing in the menu points to them. `migrate check` lists what the old instance has of them.

| What | Instead |
|---|---|
| Toolbar on your own site, heatmaps, product tours, web experiments without code | Actions by selector, typed by hand |
| Data warehouse: sources, saved views, models, revenue analytics | SQL on events |
| Workflows and messaging | Destinations |
| Notebooks and comments | Text tiles on dashboards, annotations |
| Assistant in the app (PostHog AI, Max) | The [MCP server](ai.md#mcp-server) with an assistant of yours |
| Metrics of OpenTelemetry | Logs and traces work |
| Conversations, support, user interviews, links, live debugger, endpoints | - |
| Managed proxies, billing, approvals of changes, sidebar folders, own colours for charts | A proxy of yours |
| Site apps: code that runs in the browser of visitors | Put it in your site |
