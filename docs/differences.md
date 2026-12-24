# Differences from PostHog

What is different or missing here, compared with a self-hosted PostHog. First what you will notice after
the move, one line each, in the order in which it shows. Then the details. Every row was checked against the
code on 2026-12-23, for v0.1. The rows that v0.2.0 changed come from reading its code: nothing of it was compiled or run yet.

To add one, add a row to the details: what, why, what a user notices, what to do instead (`-`: nothing). Add
a line at the top if a normal user sees it. Delete both when it is solved. No row for what works as in PostHog.

## What you will notice

### Numbers that change

Most numbers are the same: they were compared with a real PostHog, question by question, and most answers
that differed were counted again from the events ([README of the comparison](../tests/differential/README.md)).
These are others:

1. **Old experiments** can show other results, since PostHog's old way of counting is gone. A note says so at each metric.
2. **An insight that could not be moved completely** says "Can be wrong" on its tile, and what was lost on its page.
3. **Average session length** can be much shorter: a "session" of several weeks, from a device with a wrong clock, is cut.
4. **The minimum of a property with a breakdown** is the real one. PostHog shows 0 there.
5. **Sums in another currency** differ by a little since 2025, as the exchange rates come from another source.
6. **Lists of people** behind a number have exactly the people that the number counts. PostHog's are sometimes longer.
7. **Cohorts** have no members without a profile, that is, people who were never identified.
8. **`count(DISTINCT person.id)` in SQL** is larger: PostHog counts everybody without a profile as one person.
9. **Retention in 24-hour windows with a breakdown** can show other values on lines of their own. The numbers of each are the same.
10. **Rounding** changes no number that a page shows. Times in funnels are exact, where PostHog is off by less than a
    microsecond. With smoothing, very small averages can come in another order.

### Things that look different

1. **The pages and the menu** follow PostHog in layout and flow since v0.2.0, in our own look. Old links and bookmarks lead to the page that has the same content.
2. **Sign-in** is by address and password. Who only used Google, SSO or a passkey needs a new password once, and so does whoever has a passkey as the only second factor.
3. **Slack** needs the address of an incoming webhook, once for each channel. Until then nothing is sent there.
4. **Large dashboards** fill up tile by tile, since two queries run at a time.
5. **Recordings** show no pictures and fonts from other servers until you press a button.
6. **Reports by mail** have tables of numbers with small charts made of letters, and no pictures. A dashboard can be saved as PNG and PDF in the browser.
7. **Issues** belong to people and not to roles.
8. **Mails** about new members, errors assigned to you and failing destinations are off until you switch them on. PostHog sends them without asking. Whoever is mentioned in a comment gets a mail.

### Things that are missing

1. **Regions** of new events, such as states, until you use a file of MaxMind: [install.md](install.md#3-countries-and-cities). Countries and cities are there.
2. **Whole products:** heatmaps and the toolbar, data warehouse, notebooks, workflows, the AI assistant in the app. [All of them](#not-built).
3. **Recordings** have no clips, GIF or MP4. Of saved filters from PostHog some parts are left out, and the collection names them.
4. **Transformations** and apps that change events when they arrive.
5. **Destinations** for CRMs, ads and data stores, and batch exports to anything but S3.
6. **Accounts:** no SSO, no passkeys and no roles.
7. **Summaries by AI** of answers, issues and recordings, and evaluations of AI calls.
8. **SQL** on tables of a data warehouse. Tables of PostHog itself, such as flags, work in the editor and the API, and not in saved insights.

## Details

### Numbers

| What | Why | You notice | Instead |
|---|---|---|---|
| Metrics of old experiments count in another way after a move. Funnels are measured against everybody exposed and not against the first step; trends count all events of a person after the first exposure and not those that carried the variant. The time window of an old funnel goes, its order stays | PostHog calculates the old forms no more, and converts them in the same way | Other numbers than PostHog showed before, with a note at each metric. Some cannot be converted and have no numbers | [migration.md](migration.md#metrics-of-old-experiments) |
| An insight that lost a part in the move is calculated without it | The part does not exist here, or its format is unknown | "Can be wrong" on the tile, and the lost parts on the page of the insight. `migrate check` and `migrate copy` name them | Correct it in the editor and save |
| Sessions are looked for up to 3 days around the range | Speed | A "session" that lasted for weeks is cut, so averages of the session length can be far smaller | - |
| Sessions whose id is no UUID of version 7 count too | They are found by their events | More sessions than in PostHog, which has none for them. Only old or own SDKs send such ids | - |
| The minimum of a property with a breakdown is the lowest value | PostHog begins at 0, so it never shows more than 0 | Real values where PostHog shows 0 | - |
| Exchange rates from 2025 on are others: ECB each working day, and U.S. Treasury each quarter for rare currencies. They end with the day of the release | PostHog pays a service, and a server here never downloads anything | Converted sums differ a little: at most 1.3 % for all currencies together in our comparison. For rare currencies it is more. The page says up to which day there are rates | Update to a newer version: [how the rates are updated](insights.md#currencies) |
| The people behind a point are those that the point counts | PostHog lists those of the whole week or month if the range begins within it, everybody behind "Other", and those of all series behind stickiness | Shorter lists, as long as the number says | - |
| Only negative criteria are allowed in a cohort; persons without a profile are never members; a new criterion cannot name a deleted cohort or action, or have a number above 1e308 | Clearer | Other members than PostHog in such cohorts, or an error when saving. PostHog saves the number and then never calculates the cohort | [cohorts.md](cohorts.md) |
| `person.id` in SQL keeps people without a profile apart | PostHog gives them all the same empty id, so it counts them as one person | `count(DISTINCT person.id)` is larger here, and groups by `person.id` have no large one for all of them. `person_id` counts the same in both | - |
| Retention by hour shows every hour when summer time ends | PostHog counts the hours by the local clock and leaves out the last one | One row more than PostHog for a period with that night | - |
| Retention in 24-hour windows with a breakdown is empty if nobody begins | PostHog takes 1970 as the beginning of everyone else | No tables of zeros | - |
| Retention in 24-hour windows with a limited breakdown shows the largest groups by the people who begin | PostHog also counts people who never begin, so it may hide a larger group under "Other" | Other browsers can have a line of their own than in PostHog. The numbers of each are the same | - |
| Compared with the period before: a total by hour has two periods of equal length, and the days have their own dates | PostHog ends the earlier period at 0:00 of its last day, and writes some dates of the current one next to it | A larger total for the period before | - |
| With smoothing, the values of a breakdown that get a line of their own are chosen before the averages are rounded down | Exact rounding would need one more step over all values | Only if averages are small: a value with 1.9 on each of three days (shown as 1, 1, 1) comes before one with 1, 2, 2 | A higher limit of values |
| Times to convert in funnels are exact | PostHog calculates with rounded fractions | Differences below a microsecond, which no page shows | - |
| `modifiers` and `samplingFactor` are ignored | Not needed for speed | Exact numbers where PostHog estimates | - |
| Web analytics: the table of frustrating pages also has rows without a comparison, and languages have no `-` at the end | Mistakes of PostHog | Rage clicks where PostHog has an empty table, `ja` and not `ja-` | - |
| Bots are known by their user agent only | PostHog also knows networks of crawlers and rules of the project (`customBotDefinitions`), and a project can say that visitors without cookies are no bots though their user agent is missing (`cookielessTrafficIsRegular`). Both settings are copied and not used | Some bots count as people, and visitors without cookies count as bots if their events have no user agent. `migrate check` names projects with these settings | A property filter |
| Web analytics has one rule for bounces, that of PostHog without settings | Settings of a project for it (`bounceRateDurationSeconds`, `bounceRatePageViewMode`) are copied and not used | Another bounce rate, if a project had such a setting. `migrate check` names them | - |
| `created_at` of a person has milliseconds | PostHog cuts them | Differences below a second | - |
| A wrong date in a filter is an error | PostHog takes the current time, and nobody sees it | An error | Correct the date |

### Data and queries

| What | Why | You notice | Instead |
|---|---|---|---|
| Places of addresses come from DB-IP City Lite, not from MaxMind | The licence of MaxMind does not allow to pass its file on | Some cities differ from PostHog, there are no codes of regions, and "Regions" in web analytics is empty | [Use a file of MaxMind](install.md#3-countries-and-cities) |
| Events are not changed when they arrive: no transformations, plugins or apps. Only the place of the address is added, and rules of PostHog that drop events by name or person go on after a move | Not built | Events arrive as the SDK sent them, with what a transformation would have removed | Change or drop them in `before_send` of the SDK |
| Properties of a person or group made of very many small values, such as a list of 40,000 small objects, can be over the limit of 640 KB although their text is shorter: more than about 25 MB in memory in one property. What one event sets is not even read above about 96 MB in memory | A single event must not fill the memory of a small server | The event is stored, its `$set`, `$set_once` and `$unset` do nothing, with the warning `person_properties_size_violation` under "Ingestion warnings". For a group there is no warning. An event with tens of thousands of names in `$groups` belongs to no group | Shorter lists, or a text with JSON |
| Each event is stored with a copy of its person, but persons with more than 8 KB of properties get at most 32 MB for these copies in one round of storing. After that, the events of the round show only the smallest properties of such a person, up to 1 KB each and 8 KB together, and all that the event itself sets. This takes one large person with many events, or, after an outage, 3,300 events of persons with 10 KB each. If a round has more than 64 MB of different large persons, the rest of them show only what the event sets, or are some events old | 5,000 events of one person with 640 KB would be 3 GB, and the events of everybody else would wait for it | The persons themselves are complete, and no event is missing. But for these events, destinations, exports and questions that use the person as it was then can miss properties: the long ones, and the largest of the others. So a destination with a filter such as "is not" or "is not set" can send an event that it should not send. The log of the app says `many events of large persons` with their number, and `ingest_events_shortened_total` counts them. The limit of 64 MB is only in the log, as `too many large persons` | Keep long texts in the event, not in the person |
| The dry run of the filter that drops events shows what it would drop of the last 24 hours, and does not count on | Simple | The number does not grow while the dry run is on | Open the page again |
| No heatmaps, and their data is not stored | Not built | There is no switch for them, and the web SDK is told not to send their data. If your code turns them on (`enable_heatmaps`), there is a warning `heatmap_not_stored` under "Ingestion warnings"; other events are fine. `migrate check` names the projects that have them on | Take the option out of your code |
| Two queries run at the same time, each with up to 60 s, or 120 s for insights, and one more for somebody who has waited for 3 s and has none running. Only one of them may read all of the JSON, see the next row | Made for a small server | A large dashboard fills up tile by tile, and a second long query says that it waits | Results are kept for some minutes, so the next person waits less |
| Filters on some `$` properties read all of the JSON: `$set`, `$insert_id`, `$device_id`, `$pageview_id`, `$groups`, stack traces, texts of AI and settings of the SDK. The full list is `LEFT_OUT` in `crates/query/src/hogql/schema.rs` | Nobody filters by most of them, and a copy would need much disk | The results are the same, but months of events take minutes, with up to 180 s | A property of your own, or a shorter time |
| SQL has no `query_log`, `log_entries`, `heatmaps` and warehouse tables. Of `system.*` there are 25 tables and `system.information_schema`, only in the editor and at `/query/`, and only what the caller may read: a key needs the scope of each table. `system.groups`, `ingestion_warnings` and `logs_views` are missing | The others belong to parts that do not exist. The rows of `system.*` are in Postgres and travel in the request | An error that says so, also for a saved insight that names `system.*`, and with a hint if the rows need more than about 40 kB. The check in the editor marks these tables as unknown | `events`, `persons`, `sessions`, `groups`, `cohort_people`, `logs`, `trace_spans`; fewer columns or a `LIMIT`; the [API](compat/rest-api.md) |
| SQL functions that do not exist: `matchesInsight`, `embedText`, `languageCodeToName`, `explainCSPReport`, `tumble`, `hop`, edit distances, `geo*`, `h3*`, `bitmap*`; also `{% %}` templates, `$virt_revenue` and `$virt_mrr` | Not built, or they ignore the time limit | An error that names the function | [hogql.md](hogql.md#differences-from-posthog) |
| A subquery in SQL cannot use columns of the query around it | Not built | An error | A join |
| Insights cannot use tables of a data warehouse | No data warehouse | Such a series is an error | Send the data as events |
| Shared pages do not draw the limits of alerts | Visitors may not read alerts | The chart without the lines | A goal line at the limit |
| The choice to leave out test users is remembered for insights only | Each list has it in its address | A list starts with what the project says, or without | "Enable this filter on all new insights" (Settings, Customization) |
| SQL insights: horizontal bars have no goal lines and no form of dates, and several columns are bars below each other. Bars with a colour for each category ignore the settings of the axes. A pie puts more than eight parts together | Rarely used | Our own looks in these places. The settings are kept | - |
| In the SQL editor, "back" in the browser leaves the page and does not undo a change of the text. The name of a saved insight is stored at once, and "Save as" offers only an insight | Simple. Saved views and endpoints belong to a data warehouse | PostHog waits with the name for "Update insight" | Undo with Ctrl+Z |
| The colour of a single number does not follow its direction | Rarely used | One colour. The page of the insight names it, and the setting is kept | - |
| Funnels show what goes with success or failure | PostHog has taken this view away and gives SQL for it. Ours follows the rules of that SQL, but for people who entered more than once it takes the attempt that the funnel reports | One view more. What you leave out there is kept in your browser: PostHog's old setting (`correlation_config`) has no use any more and is not copied | - |
| Text from JSON has its escapes resolved | A user wants the text | `a"b` where PostHog shows `a\"b` | - |
| `message_count` of recordings in SQL counts the stored pieces of a recording, not the uploads | Pieces that arrive together are stored as one | Smaller numbers than in PostHog, also for recordings that were copied. No page shows it | `event_count` |
| Column names that you did not choose are written as in your SQL | Clearer | Another title in a CSV file | Use `AS` |
| `raw_events`, `raw_sessions` and the like are the tables without `raw_`; a recording is one row | No wrong double counting | `Merge` functions fail, except `argMinMerge` of `first_url` and `snapshot_source` | The column alone |
| `person_distinct_ids` in SQL has only ids with an event, and `person` of a recording is found through events | Which id belongs to whom is stored in Postgres, SQL reads ClickHouse | An id that was only added by `alias` is missing; a recording without events has no person | The API `persons/` has all ids |
| `actionSteps` and `source` do not work in an `EventsQuery` | Not used by our pages | An error from the API | `actionId`, or `matchesAction` in `where` |
| Some addresses of PostHog's REST API do not exist, such as `?format=csv`, `persons/funnel/` and a key in the address | Rarely used, or not safe | 404, or 401 for the key | [rest-api.md](compat/rest-api.md) |
| `event_retention_months` is not taken over | Its default would delete events that nobody chose to delete | Events stay | `event_retention_days` |
| A batch with an event that is too large keeps all others | PostHog loses those after it | 413, but the rest is stored | Send smaller events |
| A request to our API whose JSON has very many small values is refused: over 64 MB of memory for one, and 96 MB for all requests at the same time with a session or key, 32 MB for all others | It could end the server, also before it is known who asks | 400 with "The JSON has too many values", or 503 with `Retry-After` when the memory is in use. Ordinary bodies of up to 2 MB fit. Two or three of the largest at once can get a 503, and trying again helps | Send less at once |
| Shared dashboards are put together two at a time, and their tiles four at a time | Strangers can open them as often as they like | A page shows at most 48 MB of stored results at once and asks for the rest tile by tile. With many visitors at once, a page or tile waits, and a page that waits over 30 s gets a 503 | Open it again |
| Pages do not show properties with very many small values: those of one page of events, traces, or persons and groups behind a number of an insight take at most 96 MB of memory, and those of the members of a cohort 8 MB of text | It could end the server | `$too_large_to_show` is true in their place. Everything else of the page is there, and nothing is changed in what is stored | Fewer rows, or single properties in SQL |
| "Last seen" of a person and related groups look at the last 90 days | Speed | Nothing for who has not come for longer | SQL |
| The history of a person or group names the properties that changed, without values | More people can read the history than the properties | A sentence without old and new value | The events that set them |
| Lists of persons in another order than the usual one are paged by counting | An index for each property would be large | If somebody comes in between, a row can show twice or be left out while you turn pages | Reload |
| What people delete is gone for good after 30 days: annotations, comments and surveys, also in the database | Deleted should mean deleted | PostHog keeps them | - |

### Products

| What | Why | You notice | Instead |
|---|---|---|---|
| A flag belongs to one environment | As for SDKs of PostHog, but its list shows them together | After a move the flag is only there | Make it in the other one too |
| A flag that uses a cohort with a number above 1e308 fails alone, and the person's other flags go on working. On purpose, though flags match PostHog otherwise | One broken cohort must not switch off everything else. At PostHog, all flags that need stored data fail with it, and local evaluation gets a 503 | The flag itself has `failed: true` and `internal_error`, as at PostHog. Local evaluation leaves it out, so SDKs ask the server. `migrate check` names such cohorts, the flags that use them, and flags with such a number | Change the number: [flags.md](compat/sdk/flags.md) |
| Stored properties that a flag looks at have a limit in memory: 64 MB for all requests together, as much as one person or group with 640 KB of nothing but tiny values needs. Properties that no flag looks at do not count, and what needs less than 256 KB is always read | Anybody can store such properties, and a few requests at once would end the server | Without room, or if one request needs more than all of it: flags that need stored properties have `failed: true`, `database_error` and a description that names the memory, and the answer has `errorsWhileComputingFlags`, so SDKs keep their last value. Other flags are right. `/decide` and `/flags?v=1` have no word for a failed flag and give a 503, as do the test of a flag and the count of a condition | Ask again, send the property with the request, or store smaller ones |
| A cohort has at most 10,000 criteria, with those of the cohorts in it, each as often as it is named | A few cohorts that name each other many times would fill the memory of the server | Saving a larger one is refused, and one that was copied has an error in the list | Put its members into a static cohort |
| The flags and cohorts of a project may take 64 MB of memory once they are read. A thousand usual ones need a tenth of it | One flag of 512 KB can take 50 MB if it has nothing but tiny values, and every request of an SDK needs them | Flags beyond that are missing, and the answer has `errorsWhileComputingFlags`, so SDKs keep the last value. A flag that uses such a cohort fails | Make them smaller |
| The conditions of a flag have a limit in memory: 16 MB. Those of one page of the list of flags may take 32 MB together | A flag of 512 KB can take 100 MB if it has nothing but tiny values, and a list has up to 500 flags | Such a flag cannot be saved. In a list, `filters` can be `{"$too_large_to_show": true}`. The page of the flag shows them. Lists with a hundred thousand values fit | Fewer values, or a cohort |
| Of an id before login (`$anon_distinct_id`) with over 400 characters, the first 400 count | Anybody can send one, and it is stored for every flag that keeps its value after login. PostHog cannot store it | Those flags have a value, which stays. At PostHog they fail with `hash_key_override_error` if the person is known | Shorter ids |
| Flags whose conditions are in version 2 have no answer | PostHog still tries that format out | The flag is missing for SDKs, which keep the last value | Save it in the usual form |
| Parts of saved recording filters of PostHog are left out: a choice with "or" inside of other filters, events that must not have happened, inactive time, total and active length at once, comments other than "contains" and "is set", console messages other than "contains" and levels, and people in an experiment | The list of recordings cannot do them | The collection names each of them, and its list can show more recordings than in PostHog. A widget with such a filter shows no list | Other filters |
| Recordings: no clips, GIF and MP4, no summaries by AI, no issue made in GitHub or Linear, and two ready collections less | They need a browser on the server, a model or connections that do not exist | They are missing in the player and the list | A screenshot, the file of the recording, a comment |
| The filter by comments and the collection "Commented recordings" look at the 500 recordings with the newest comments | Speed | Older ones are not found | - |
| The list of recordings cuts the name of a person at 1,000 characters | Names come from anybody who sends events | A cut name, only for very long ones | The page of the person |
| Recordings show no pictures and fonts from other servers until somebody turns them on | Those servers would see who watches | Empty places where a page had pictures of its own server | The button "Load pictures and fonts from other servers" in the player; the browser remembers it |
| Recordings never load stylesheets from other servers, also not with that button | A stylesheet can read parts of the recorded page and send them to its server | Pages without their style, if the sheet comes from another origin without CORS: posthog-js writes all others into the recording. Of a page with over 10,000 CSS rules, some can be missing too | Serve the sheet with CORS and put `crossorigin` on its `<link>`; for many rules, raise `inlineStylesheetBudgetRules` in `session_recording` |
| Destinations: webhook, HTTP request, Slack, Discord, Teams, Mattermost, Telegram, ntfy and e-mail | Others need their own logins and programs | No ready template for CRMs, ads or data stores | "HTTP request" with a template |
| Slack and Teams are the address of an incoming webhook, for destinations, alerts and subscriptions | There is no app of ours that a project could be connected to | No list of channels. Copied ones for Slack are off until somebody enters the address | [migration.md](migration.md#do-these-things-by-hand-after-the-move) |
| No Hog programs in destinations, and no filters by SQL, group, session or element | Not built | An error when saving; copied ones are left out and listed | Filter by event or person, and compute in the receiver |
| Destinations do not send an event with millions of small values (over 96 MB of memory for its properties, person and groups) | It could end the server | The delivery is "skipped" and says why. Usual large events, up to 12 MB of texts or stacks, are sent. In a template, `jsonParse` refuses text with over 32 MB of values with a message | Fewer values in one event |
| The log of a destination has the error of a delivery and its facts, not its content. What the filters or trigger options left out is not counted | It would store each event again | No "filtered" in the numbers, and no input next to a delivery | "Test" shows a whole request |
| A deleted destination or export keeps its secrets, encrypted, for up to one hour | So that "Undo" works | It works at once after "Undo" | - |
| Batch exports go to S3 and the like only, and have events only | Not built | No BigQuery, Snowflake, Postgres or Redshift, and no persons or sessions | Load the files from S3 there |
| Subscriptions send tables with small charts of letters, and no pictures | There is no browser on the server | Mails and messages with numbers and a link | Open the link, or save the dashboard as PNG or PDF, which uses the print window of the browser |
| Alerts tell by e-mail, Slack, Discord, Teams and webhook. A message when one ends has to be switched on for each alert | Nobody should get more mails after an update | No message "back to normal" from alerts of before | The switch in the alert |
| Experiments have no preview link for a variant | PostHog's opens its toolbar | The button is missing | A flag with a condition for yourself |
| The history of flags has old and new values only from v0.2.0 on | They were not stored before | Older entries name only what changed. An earlier version than that cannot come back | - |
| Early access features: no mail to those who joined, and none when somebody joins | It needs workflows | The page explains it | A destination on `$feature_enrollment_update` |
| Surveys: no summaries of answers by AI, no export for Excel, and the page lists the latest 500 responses | Not built | They are missing in the results | The export as CSV has up to 50,000 |
| Web analytics: on the live page, filters on people, sessions and cohorts ask every 30 seconds. The cards of web vitals count over the whole time | A stream of events does not know them | Numbers that move in steps | - |
| Issues are assigned to people, not to roles | There are no roles, see Accounts | - | A tag for each group, by a rule |
| Tags of issues have no colours, and none are given by an AI question | Simple | Rules for tags look at properties only | - |
| Rules for tags look at each exception | PostHog looks at new issues, and once a day at the others | An issue gets its tag earlier | - |
| Tickets elsewhere are linked by their address and not made from here. No summaries of issues by AI | There is no connection to GitHub, Linear and the like | A field for the address | A destination on "issue created" |
| The timeline of an exception has no console messages, and spikes are listed from v0.2.0 on | Console messages are only in recordings. Spikes were not stored before | They are missing there | The recording |
| Large symbols of iOS, macOS and native code need more memory than the app has by default | They are read in the container of the app, in at most 60 % of its memory | "The symbols cannot be read, or there is too little memory for them" at the frames | A larger `APP_MEMORY`, see [operations.md](operations.md) |
| Names of C++ functions in frames without symbols | They stay as they came, such as `_ZN4shop4cartEv`. Names from uploaded symbols and those of Rust are readable | The name of the frame | Reading a short name that is made for it can take days, and anybody can send one |
| Very large exceptions | At most 100 exceptions and 2,000 frames of an event are kept, and an event is stored with at most 64 KB and 20 times the size it had, or 8 MB. One that takes more than 1.5 s of a processor, or over 96 MB as values (many small ones), is stored as it came, without an issue | `$cymbal_errors` of the event | Small events could otherwise take all memory or time of the server |
| No bundles of Java and Kotlin sources | Not built | Class, method and line are readable with the ProGuard mapping, but no lines of code are next to them | - |
| `posthog-cli login` does not work | It needs a login page for programs, which is not built | The browser shows "not found" | Set `POSTHOG_CLI_HOST`, `POSTHOG_CLI_PROJECT_ID` and `POSTHOG_CLI_API_KEY` |
| `TracesQuery`, `TraceQuery` and `SessionQuery`: if the prompts and answers of all traces asked for need more than 1 GB of memory, the events come without them | A small server | `$ai_texts_left_out` is true in their properties, and `inputState` and `outputState` can be missing. Costs, tokens, names and errors are all there | Fewer traces at once (`limit`), or the event itself, on the page of the trace |
| AI observability: no evaluations, data sets, clusters, playground, sentiment and reviews, and not the order in which tools are called | Not built | Their addresses lead to a page that says what to use instead | [ai.md](ai.md) |
| `$ai_` costs come from a price list in the program | No download | New models have no cost until an update | Send `$ai_input_token_price` |
| The MCP server has no sessions, so no `switch-project`. An MCP client that runs inside of a browser cannot connect | Simpler. No other site may send requests with the token of a person | Each tool takes a `project_id`, and the page for signing in asks for the project | - |
| 35 tools of PostHog's MCP server are not here though we have the product, or nearly | Not built | An assistant is told that the tool does not exist | [The list](compat/mcp.md), or `execute-sql` |
| Logs come by OTLP over HTTP only: no intakes for Datadog, Vercel and Firehose, no gRPC and no signed uploads | Not built | 404 at those addresses | A collector of OpenTelemetry between, [logs.md](logs.md) |
| Alerts on logs are alerts on an insight that counts them, checked every 2 or 15 minutes, or every hour. The insight goes with the alert | One kind of alerts | None for each service by itself. The insight is not in the list of the app, but the API shows it | One alert for each service |
| A page of logs or spans takes at most 192 MB of memory | A small server | Only with thousands of small attributes in each row: "This searches too much". Events and links of a span that take over 96 MB are left out and named by `events_too_large_to_show` | Fewer rows (`limit`), or `excludeAttributes` |
| Logs are kept as long as the project says: no rules for single services, and no metrics from logs | Not built | `migrate check` names such rules | Leave out what is not needed with a sampling rule |
| Columns of your own in the list of logs are attributes only, and in the API also paths in the body; no expressions | The SQL editor does the rest | An error from the API | [hogql.md](hogql.md) |
| `trace_id` and `span_id` of logs in SQL are upper-case hex, and not Base64 | The same as on the pages | Copied queries with such an id find nothing | Write the id in hex |
| Patterns of logs are made when somebody looks | Not built as a job | From 10,000 logs on the numbers are estimates | - |
| A sampling rule chooses by the id of the row if a log has no trace | PostHog chooses by chance | While both run, they keep different logs, and `migrate verify --logs` warns | - |
| Two times of traces are compared as a table, without flame graphs beside each other | Not built | A row opens the operation | - |
| Quick filters are on dashboards and the list of errors, not on logs | Logs have saved views | Those for logs are copied and stay unused | A saved view |
| A shared link that needs a password and has none lets in nobody | What was protected must not become open | The page says so. The link opens to everyone only when somebody switches the password off | Add a password |
| Widgets on dashboards for metrics, notebooks, support tickets and canvas apps show no content | Those products do not exist here | The name of the widget and that it cannot be shown. Its settings are kept | - |
| A widget with a setting that does not exist here shows no list. Such are the error status `archived` and `pending_release`, issues of a role, experiments with frozen exposure, and some parts of saved recording filters | A list without its filter would be wrong | The widget names the setting | "Edit settings" can remove it |
| A widget whose saved filter or view does not exist says so | PostHog then shows everything, and nobody notices | No list | Open the page of the product |
| Text tiles are written as Markdown, with a preview beside it | Simple | Not one box that shows the formatting. Buttons and keys put the signs in | - |
| A click on a result filters the dashboard by it only if it is a value of a property | No simple condition stands for a cohort, a range of numbers or a cleaned address | "Filter by this" is missing there | The filters of the dashboard |
| The picture of a tile can be seen by whoever knows its address, as in PostHog | Public dashboards show it | The address is long and random | No pictures that nobody else may see |
| Deleting a folder of the sidebar keeps what is in it | Safer | The things are still in their lists | Delete them there |

### Accounts

| What | Why | You notice | Instead |
|---|---|---|---|
| Login with address, password and second factor only: no SSO, SAML, Google, GitHub or passkeys | Not built | Who only used SSO has no password here. `migrate check` counts them for each provider and lists their ids. Whoever has a passkey as the only second factor has no password here either, so that it is not enough alone. The links to the providers are copied for later | With mail each of them uses "Forgot password?". Without mail an admin makes a link at "Members and invites", or `analytics reset-password <email>` prints one on the server. With a passkey as the only second factor, they then set up an authenticator app; who does that at PostHog before the move keeps the password |
| Nobody joins by themselves with an address of a domain, and a domain cannot be made to use SSO | It needs SSO | `migrate check` stops if a domain must use SSO, since here a password would be enough | An invite |
| Access by organisation role and private projects only: no roles, and no rights per dashboard, flag or property | Simple, see [architecture.md](architecture.md#projects-and-environments) | `migrate check` stops if such rules are in use, since access would widen | A private project |
| An API key cannot invite, change members, make a project public or change the rule for second factors | A stolen key should not give access to people | 403 | Do it in the app |
| Rights of members count always: create projects, invite, use personal API keys, see each other; also public links and allowed domains | PostHog looks at most of them only with a licence | A switch without effect there can have one after the move. `migrate check` lists the API keys that are then refused; flags in server SDKs go on | "What members may do" in the settings of the organisation |
| Allowed domains are a list, and nobody checks that a domain is yours | There is no sign-in that depends on it | People with another address lose access at once | - |
| Members who may not see each other still see who is listed in a private project with them, but not who has access as an admin or because a project is open | Simple | A shorter list than in PostHog | - |
| No "read-only MCP" | What MCP may do depends on its key | `migrate check` stops if it was on | A key with scopes that only read |
| Whoever connects an app by signing in gives it an own token for the chosen rights and projects. Signing in with a client secret does not exist | OAuth 2.1 with public clients only | A new password disconnects all apps, and so does an old token that somebody uses again | Settings, Connected apps, or a personal API key: [oauth.md](oauth.md) |
| A key sees the names of things in recents, stars and folders only with the scope for their kind | Else a narrow key would list the names of everything | Fewer rows than in the app | A key with these scopes |
| The activity log has no file for Excel and cannot be sent to a destination. Nobody is told of exposed keys | Not built | CSV only | - |
| Some settings of products are missing: data attributes of autocapture, bots of your own, time of recalculation and smallest effect of experiments, required tags and a question before a change of flags, usual look of surveys | Nothing here would use them, and a switch without effect misleads | They are missing | - |
| Comments were not copied from PostHog | They came with v0.2.0, after the move | Discussions start empty | - |
| Sessions end after 14 days without use, and after 90 days in any case | One rule for all | `migrate check` warns if an organisation had a shorter time | - |

## Not built

Whole products. Nothing in the menu points to them. `migrate check` lists what the old instance has of them.

| What | Instead |
|---|---|
| Toolbar on your own site, heatmaps, product tours, web experiments without code | Actions by selector, typed by hand |
| Data warehouse: sources, saved views, models, revenue analytics | SQL on events |
| Workflows and messaging | Destinations |
| Notebooks | Text tiles on dashboards, annotations, comments |
| Assistant in the app (PostHog AI, Max) | The [MCP server](ai.md#mcp-server) with an assistant of yours |
| Metrics of OpenTelemetry | Logs and traces work |
| Conversations, support, user interviews, links, live debugger, endpoints | - |
| Managed proxies, billing, approvals of changes | A proxy of yours |
| Site apps: code that runs in the browser of visitors | Put it in your site |
