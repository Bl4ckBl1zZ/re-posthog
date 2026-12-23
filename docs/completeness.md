# Completeness

What of v1, v2 and v3 works in the app, what proves it, and what a daily user of PostHog misses. Found by
reading code and tests at 7fc77b15 on 2026-12-23. No test was run for this page; which runs passed is in
[PLAN.md](../PLAN.md).

- **Proof:** names like `persons` are browser tests on the real program and databases, `tests/e2e/specs/<name>.spec.ts`.
  `web/e2e` are browser tests on a fake server: they prove the page, not the numbers.
- **[new]**: no document named this gap before. All others are in [differences.md](differences.md), if no other
  place is given.
- **Severity**, of the worst gap in the row. *Blocks*: something promised cannot be done, and there is no way around it
  in the app. *Annoying*: a daily user notices, and there is another way. *Minor*: few notice.

| Feature | Proof | Gaps | Severity |
|---|---|---|---|
| **v1** | | | |
| Capture | `basics` (live events), `web` (install page until events arrive, live view); `tests/sdk/run.ts` with real SDKs; `crates/capture/tests`, `crates/ingest/tests/pipeline.rs`; loss: `tests/crash/run.ts` | No transformations, heatmaps not stored. [new] No switch for cookieless tracking, though a warning tells people to turn it on in the settings. [new] The switch "Heatmaps" is offered, and its data is then dropped | Annoying |
| Persons | `persons` (find, filter, change, merge, split, delete), `web` (a person with everything that is linked); `crates/persons/src/tests` | [new] The name of a person is always `email`, `name`, `username` or the distinct id: the project's own choice (`person_display_name_properties`) is not used, not copied, and `migrate check` does not say so. [new] No CSV export of persons, of cohort members or of the people behind a number. [new] No deleting of several at once, only by API | Annoying |
| Groups | `persons` (groups with events and people); `crates/api/tests/insights`, `crates/flags/tests` | [new] The page of a person does not list their groups | Minor |
| Trends | `pages` (each kind opens without an error), `cohorts` and `dashboards` (one number checked); numbers: `crates/query/tests/trends.rs`, `golden.rs`, `tests/differential`; editor: `web/e2e/insights.spec.ts`, `web/src/features/insights/*.test.tsx` | [new] No browser test builds a trend in the editor and checks its numbers on the real stack. [new] The editor cannot combine several events into one series; copied ones are shown and kept. [new] No settings for values on the chart, several axes, trend lines, hidden weekends, or colours and names per result | Annoying |
| Funnels | As trends; `crates/query/tests/funnels.rs`, `funnels_random.rs` | [new] No such browser test. [new] No correlation analysis. [new] Optional steps work on the server, but the editor cannot set them. [new] Counts persons or groups only, not sessions or an SQL expression | Annoying |
| Retention | As trends; `crates/query/tests/people_over_time.rs` | [new] No such browser test. [new] On the server but not in the editor: cumulative, own brackets, least number of events, 24-hour windows, sum or average of a property | Annoying |
| Paths | As retention | [new] No such browser test. [new] On the server but not in the editor: cleaning of addresses on or off, paths before, after or between steps of a funnel | Annoying |
| Dashboards | `dashboards` (template, filters, text, layout, people, link, groups, widgets, deleting), `features`; `crates/product/tests/api.rs` | Widgets cannot be added. [new] No breakdown for the whole dashboard | Minor |
| Cohorts | `cohorts` (criteria, CSV list, action, people behind a number, a query), `features` (decides a flag), `dashboards` (saved from a chart); `crates/cohorts/tests/cohorts.rs` | None but the export of members, see persons | - |
| Feature flags | `features` (made, off, reaches the SDK), `persons`; `crates/flags/tests`; `web/e2e/flags.spec.ts` (editor, repeated change, early access) | One environment for each flag. [new] Early access and planned changes have no browser test on the real stack | Minor |
| HogQL editor | `sql` (suggestions, mistakes, stop, chart, variable, `{filters}`); `crates/query/tests/parser.rs`, `isolation.rs`; `tests/differential/sql_questions.py` | No `system.*`, no warehouse, some functions | Minor |
| Session replay | `replay` (real SDK: recorded, played, console, network, found, shared, deleted), `features`; `crates/replay/src/tests`; `web/e2e/replay.spec.ts` | [new] The list cannot be filtered by properties of person, event or session (country, browser, plan), by cohort, or without internal users. The API can. Around it: the recordings of a person, or behind a number. [new] Saved filters copied from PostHog open as an empty playlist, without a word. [new] Recording triggers (address, event, linked flag) are kept and sent to SDKs, but no page shows or changes them. No comments, no AI summaries | Annoying |
| Several organisations | `basics` (others stay closed), `web` (invite, new password, renamed); `crates/api/tests/accounts/{organizations,access,deletion}.rs` | **[new] Nobody can make a second organisation:** no page has it, and the API refuses keys. Copied ones work, with a switcher. Nobody can change their e-mail address or delete their account (listed in PLAN.md only). No SSO, no roles | **Blocks** |
| Projects | `web` (settings, token, deleting), `basics`; `crates/api/tests/accounts/teams.rs` | [new] A second environment can only be made by API; copied ones work. [new] No page for "use the person's current properties" and "store no persons" | Minor |
| **v2** | | | |
| Web analytics | `web-analytics` (numbers, panels, filters, goal, live, web vitals, attribution); `crates/query/tests/web.rs` | No saved filters. [new] No page of sessions | Minor |
| Error tracking | `errors` (source maps of real bundlers, wrong key, rules, resolved and back, spikes), `features`; `crates/errors/src/tests.rs` | No tickets elsewhere, no AI summaries. Large symbols of iOS need more memory than the default. [new] No browser test of symbols of iOS or Android | Minor |
| Experiments | `experiments` (draft, real SDK, results, shipped); `crates/experiments/tests/{api,statistics}.rs` | [new] Copying to another project only by API | Minor |
| Surveys | `surveys` (types, targeting, repeating, widget, API, hosted page), `features`; `crates/surveys/tests/api.rs` | No AI summaries. | Minor |
| Destinations | `webhooks` (each new event); `crates/destinations/src/tests.rs`, `tests/s3.rs` | Fewer targets, no Hog code, exports to S3 only. [new] No browser test makes an export; the files are checked on the server | Annoying |
| Alerts, subscriptions | `webhooks` (an alert fires); `crates/alerts/tests/alerts.rs`; `web/e2e/alerts.spec.ts` | [new] No button for either on an insight or dashboard, only on the page Alerts. [new] No browser test of a subscription on the real stack. No message when an alert ends, no pictures | Minor |
| **v3** | | | |
| Logs, traces | `features` (sent with OpenTelemetry, found), `pages`; `crates/logs/src/tests.rs` | No columns of your own. [new] Saved views for logs, none for traces | Minor |
| LLM observability | `features` (a call with its messages), `pages`; `crates/ai/tests/api.rs`, `crates/query/tests/ai_traces.rs` | No evaluations, data sets or playground. [new] Prompts have no browser test on the real stack | Minor |
| AI, MCP | `crates/api/tests/ai.rs` (from the SDK to the assistant); page: `web/e2e/ai.spec.ts` | No assistant in the app. [new] The page itself is only tested on the fake server | Minor |
| **Operation** | | | |
| One-command install | `setup` (first account); `deploy/test/{install,real,dokploy}.sh` | **[new] No version is published:** the repository has no tag, so `git clone --branch v0.1.0` in [install.md](install.md) fails, and the workflow that publishes images only does so for a tag. PLAN.md has the release as its last step | **Blocks** |
| Automatic migrations | `crates/core/tests/schema.rs`; `deploy/test/{update,update-real}.sh` (under load, back, one that fails) | None | - |
| Backup and restore | `deploy/test/{backup,s3,faults,full-disk,log-real}.sh`; `crates/capture/tests/disk_log.rs` | None | - |
| `migrate check` | `crates/migrate/tests/{check,gaps,lost,source,variants}.rs` | [new] Does not name settings that have no effect here, such as the names of persons, and saved recording filters | Annoying |
| `migrate mirror` | `crates/ingest/tests/mirror.rs`, `crates/api/tests/mirror.rs`, `rehearsal.rs` with a real PostHog | None | - |
| `migrate copy`, `verify` | `crates/migrate/tests/{copy,copy_products,history}.rs`, `crates/api/tests/whole_move.rs` with a real PostHog | None | - |
| `migrate cutover`, `rollback`, `close` | `crates/migrate/tests/{copy,lost}.rs`, `crates/api/tests/whole_move.rs`, `whole_move/back.rs` | None. The tests with a real PostHog need one, so they do not run with the others | - |

## Rows of differences.md that no longer hold

- "Experiments: no breakdown of metrics and no quantile metrics": the editor has both
  (`web/src/features/experiments/metric-dialog.tsx`).
