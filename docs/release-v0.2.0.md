# Report on v0.2.0

**The image for ARM64 is built, that for x86-64 is not.** See [the files](#the-files). The [server](#tests-of-the-server) and the [web app](#tests-of-the-web-app) were compiled and tested. What is still missing is marked as **OPEN** on this page.

This page says what is new since [v0.1.1](release-v0.1.1.md), what changes for programs that use the API, and what is not known. What still works in another way than in PostHog is in
[differences.md](differences.md).

## Is it ready?

**It is installed since 24 December 2026, 20:05 UTC**, from commit 384f107f, on the order of the owner. Two tests in a browser on a real server had
not passed yet: many flags at once (a mistake in the test), and a real visit that is recorded and played (a slow machine is likely, not proven).
During the switch, all 120 requests to both addresses were answered, and the 11,886,893 events of the days before were all there. A backup was made
right before. The way back is a restore of it with v0.1.1, see [below](#the-way-back-to-v011).

## In short

- **The app now looks and works like PostHog in most places.** 560 flows that differed were found by reading ([the list](ux/README.md)). Most were rewritten, in 15 parts at the same time.
- **Assistants can sign in to `/mcp`** with OAuth, and find most tools under PostHog's names.
- The databases only get more tables and columns. No row of events is touched, and ClickHouse has no new migration.
- **The risk is its size:** about 1,300 files changed, with 163,000 new lines, written in parts at the same time.

## What is new

Every page was opened in a browser on a real server, see [the tests of the web app](#tests-of-the-web-app). Nobody has tried all of it by hand.

| Part | New |
|---|---|
| The frame | A sidebar with stars, recently opened things and folders, which each person arranges. A search for everything, with commands. Reminders, and mails when an issue is assigned to somebody, somebody is mentioned, or a destination fails |
| Dashboards | Move and resize tiles at any time, with undo. Groups, more kinds of tiles, templates of the organization, copies to other projects, pictures and PDF. Each person can choose their own home page |
| Insights | Apart to look at and to edit, with drafts. More kinds of charts, the people behind a point, any insight as SQL, a history that says what was changed |
| SQL editor | Tabs, running only the statement at the cursor, earlier versions, the result beside its chart, variables and filters. `{filters(column AS timestamp)}` works too |
| People | A page each for persons, sessions and live events, with saved views and chosen columns. A card for a person wherever one is named. Deletion can include recordings |
| Events and actions | A page for each event, property and action. Changes to many at once, owners, and where a thing is used |
| Recordings | The list beside the player, watched and unwatched, collections, comments at a moment, groups of triggers, and a kiosk |
| Flags, experiments, early access | Versions with a way back, changes to many flags, schedules that repeat, a test for one person, messages when a metric changes |
| Errors | All settings on one page, spikes, links to tickets, rules that can be tried first, releases with their commit |
| Surveys | A guide to make one, filters of the answers, and deleted surveys can come back |
| Logs and traces | Values to filter by beside the list, comparison of patterns, alerts in four steps that show when they would have fired, rules that drop logs, a tree of calls, operations |
| AI | Users, sessions, tools and errors of AI calls, versions and labels of prompts |
| Destinations and exports | A test before saving, metrics, sending again what failed, weekly exports, filters, encryption |
| Web analytics | Saved views, a report for a page, a live view, a check of the setup, comparison with the time before |
| Alerts and subscriptions | A guide in steps, a message when an alert ends, Microsoft Teams |
| Settings | Search, invites for many at once, the end of a member's access with a list of what they leave behind, new values for keys, first steps for a new project, a log of all changes with a CSV export |
| [MCP server](ai.md#mcp-server) | OAuth, protocol 2026-07-28 and four older ones, 322 tools, 315 of them with PostHog's names. Dangerous ones ask first |
| SQL editor and `/query/` | 25 more tables of `system.*`, such as `system.insights` |

**Mails:** those about new members are off until an organization switches them on. A mention in a comment sends a mail only to the person who is mentioned.

## Changes of the API

Most addresses only got more. **A program that uses one of these must be looked at before the update:**

| Address | Before | Now |
|---|---|---|
| `PATCH …/home/` with `primary_dashboard` | Changed the home page of the project | Changes only that of the person who asks. `project_dashboard` changes the project's |
| `DELETE …/surveys/{id}` and `…/annotations/{id}/` | They were gone at once | They are hidden and can come back. After 30 days they are deleted for good |
| `…/activity_log/`, `detail.changes` | Only names of fields | Also `{field, before, after}` |
| `…/persons/?order_by=`, with HogQL that is more than a property or a column | There was no `order_by` | Needs the scope `query:read` |
| `…/session_recordings` with `commented` or `comment_text` | There were none | Needs the scope `comment:read` too |
| Deleted destinations and exports | Their secrets were gone at once | Kept, encrypted, for up to an hour, so that they can come back |
| `POST …/cohorts/` for a list of persons, with `filters` | They were dropped without a word | They are kept |

New are, among others: stars, folders, reminders and comments; `saved_views/`; versions of insights and flags; the query `SessionsQuery`; sums of logs and traces; metrics and new attempts of
destinations and exports; OAuth, described in [oauth.md](oauth.md). Many addresses of PostHog that ours names in another way are translated (`crates/api/src/compat`).

What SDKs send and get did not change: the tests with 12 real clients passed on the server of this version.

Answers to changes of many flags at once are in PostHog's shape now: `{deleted, errors}` and `{updated, skipped}`.

`web/openapi.json` and `web/src/api/schema.d.ts` were made again from the compiled server.

## Migrations

All are for Postgres, and none rewrites a large table. 0057 and 0063 do not exist.

| Number | For |
|---|---|
| 0053, 0054 | Sidebar, folders, mails and reminders |
| 0055, 0056 | Comments. Pictures, invites and keys |
| 0058 | Versions of insights, the last 200 of each |
| 0059, 0060 | Own home page. Templates and annotations |
| 0061 | Microsoft Teams, texts of subscriptions, saved views of web analytics |
| 0062, 0064 | Who watched a recording. Deletion of a person's recordings |
| 0065, 0066 | Saved views of persons. Owners of events |
| 0067, 0068 | Versions of flags. Messages of experiments |
| 0069, 0070 | Spikes. Links of errors, and deleted surveys. From here on, a deleted survey no longer keeps its name for itself |
| 0071, 0072 | What rules for logs dropped. Destinations and exports |
| 0073, 0074 | OAuth. Confirmations of dangerous tools |

0061, 0070 and 0072 replace a rule on a table by a wider one. All others only add.

An update of v0.1.1 with data passed: the new version answered after 1.6 s, and ran 70 migrations in all.

### The way back to v0.1.1

Tried under load, with a backup that v0.1.1 made right before the update. **v0.1.1 runs again, and has all events up to the backup.** What is lost depends on how it is restored:

| | Events and recordings after the backup | Changes to settings, dashboards, flags and people after the backup |
|---|---|---|
| Plain restore | **Lost.** In the test 534 of 534 | **Lost** |
| Restore with `--keep-log` | Kept, as far as the log on disk still has them. In the test all 4,080, also after a migration that failed | **Lost** |

In both cases all that only v0.2.0 has is lost, such as folders, reminders, comments of new kinds, versions and saved views. A backup holds what was stored when it read
the table: of 822 events that arrived from 5 s before it began until it ended, 534 were in it.

## What was checked, without running anything

Scripts compared the text of the files. That finds missing files and names, and says nothing about types or how anything behaves.

- Every import, every name in it, and every module of Rust exists. Brackets fit.
- Components and functions are called with fields and numbers of arguments that they have.
- Links lead to pages that exist, and the web app asks for addresses that the server has.
- Statements for Postgres have as many values as places, and name columns that a migration made.
- The TypeScript files without markup can be read as TypeScript. Those with markup (`.tsx`) were not tried.
- Two reviews of security read the changes. What they found is fixed, with tests that have not run.

## Tests of the server

On 24 December 2026, on the code of this version before the release images were built, with x86-64 and made-up data only. The suites with real programs (crashes, comparison, SDKs, load, update) ran before the last changes, which were to lists of sessions, to
filters of AI traces and to one address of the API. The tests of those ran again after them:

| Suite | Result |
|---|---|
| Types and style, documentation of the API made again | Clean |
| All server tests, on the commit of the image | 2,081 of 2,083, and 44 that only run when asked were left out. The two failures were mistakes in the tests: they did not wait for a row, or asked for logs of the last minute, which that list never shows. Both are corrected and pass |
| Crashes, databases away for up to 2 min | Passed twice: 499,800 events and 4,998 recordings, **none lost, none doubled** |
| Results compared with a simple model, 9 runs | No difference |
| Real SDKs, 12 clients | Passed |
| Update of v0.1.1, and three ways back, on the commit of the image, with a program for x86-64 without optimisation | Passed, see [above](#the-way-back-to-v011) |
| PostHog's own MCP server beside ours | No tool that only reads failed, see [there](compat/mcp.md) |
| Load, in turns with v0.1.1 on the same machine | Passed. Ordinary load: 4.4 % CPU, the same as v0.1.1. Overload: 7 % more events than v0.1.1, and none lost in either |
| Attacks | Passed: rights of others, limited keys, 59,778 requests with bad input to 585 routes, requests of many at once, proxies, and SDKs that catch up. Slow connections of one kind at a time passed once and **failed in 5 checks** in the run before, whose report is lost. **Failed too: 32,000 slow connections at once.** No event was lost, but see [Known limits](#known-limits) |

### Heaviest pages

30 million events of 500,000 persons in 60 days, a million AI events, 10 million logs, 5 million spans and up to 100,000 recordings, with the limits of `deploy/compose.yml`:
2 CPUs, 4 GB in all and 2 GB for ClickHouse (`tools/test/run pages`). No query ran out of memory. The most that one needed was 498 MB. Seconds, the first time, without a cache. The
machines of the runs differ by up to twice in speed:

| Page | 7 days | 30 days |
|---|---|---|
| Sessions, newest first / by duration / with an event | 0.7 to 1.4 | 2.0 to 3.6 |
| Sessions, filtered by an event and by persons together | 3.7 to 4.2 | **17** |
| Sessions, sorted or filtered by the number of page views | 2.6 to 6.1 | **17 to 26** |
| AI traces, plain / of some persons | 0.4 / 0.6 | 2 to 6 / 2.3 |
| AI traces with a word in the prompt: in most / in few of them | 1.8 / 1.0 | 5.6 / 3.5 |
| Weekly digest | 3.9 | 12, then kept for a while |
| Web analytics: one tile / all at once | up to 2.8 / 7 | up to 8.6 / 22 |
| Errors, logs, spans, recordings | up to 1.8 | up to 1.5, logs and spans were asked for 7 days |

"Last seen" of 100 persons takes 3.6 s, of the people of a group up to 2.4 s. Lists of persons take up to 0.4 s, and of events up to 2 s.

## Tests of the web app

On 24 December 2026, on `95c4251f`, with x86-64, Chromium and made-up data only:

| Suite | Result |
|---|---|
| Types and style | Clean |
| Tests of the web app | 1,428 of 1,428 |
| Pages in a browser on a fake server, wide and on a phone, light and dark | 704 passed, 20 skipped: they need a mouse or a wide screen, which a phone does not have |
| In a browser on a real server | **123 of 125**, among them 215 addresses of all pages, wide and on a phone, without a failed request, an error or anything too wide |

The two that failed did not run again, since the hours for it were used up:

- **Many flags at once:** a mistake of the new test. Such changes are only tested on the fake server, and in the tests of the API.
- **A recording of a real visit** was still loading after 5 s, while other tests used all of the machine. The same test passed some hours before on an older commit, and the other tests that play recordings passed in this run.
  That it was only slow is likely, and not proven.

The first runs on a real server found four mistakes of the pages. All are fixed in `95c4251f`: web analytics was too wide on phones, the numbers of early access were old, warnings of an experiment stayed after a refresh,
and the address of a new alert on logs led nowhere.

## Without a result

These have not run on v0.2.0:

| Suite | Last result |
|---|---|
| The image for x86-64, and anything on a real ARM server | Never. The image for ARM64 passed its tests under emulation |
| Long runs: a month of load, the budget of memory and CPU with 15 million events, `soak`, a million persons | On v0.1.1 or before, see [there](release-v0.1.1.md) |
| Moving a whole project from PostHog | On v0.1.1 |
| Tagging, archiving and deleting many flags at once, in a browser on a real server | Never. The new test looked for a wrong name and stopped at its first click. It is corrected, and has not run again |
| An assistant that signs in to `/mcp` | Never |
| Browsers other than Chromium, and mails that really arrive | Never |

## The files

| File | Size | SHA-256 |
|---|---|---|
| `analytics-arm64.tar.gz` | 111,934,070 bytes | `f82b32ad1fd5027d0d7a9d01f14cfe9519120ec9c9143e548a291ee3f9d4b948` |
| `analytics-amd64.tar.gz` | **OPEN** | Not built |

It was built from `384f107f4b1271a59acb44c8a552510d349ab0c1`, and says so when asked for its commit. As in v0.1.1, the version it reports is still `0.1.0`, so look at the commit.

**`deploy/compose.yml` is the same as in the branch `release-v0.1.1`**, and no setting is new. An installation from there changes only two things: the branch or commit
that it gets its files from, and `ANALYTICS_IMAGE`. If it still has the file of `f542c19f`, the labels for Traefik change too: 1,500 waiting requests of one address and not 500, 29 tries and not 40,
no `retry.timeout`, and `noop@internal` for refusals.

## Known limits

Those of [v0.1.1](release-v0.1.1.md#known-limits) stay. In addition:

- **`system.*` works only in the SQL editor and at `/query/`**, not in saved insights, and the check in the editor marks these tables as unknown. A query whose rows from there are more than about 40 kB fails with a hint.
- **35 tools of PostHog's MCP server are missing** though we have the product, or nearly. 1,035 more belong to products that we do not have. [The list](compat/mcp.md) says why.
- An insight cannot be used as a template in another project. A whole dashboard can be copied.
- A browser cannot connect to `/mcp` from another site.
- Metrics of experiments are calculated when somebody asks, so an old run shows today's numbers.
- The picture of a very long dashboard can fail, since browsers limit its size. By reading, not tried.
- **Lists of sessions over 30 days or more are slow in large projects** when they are sorted or filtered by the number of page views, clicks or screens, or by an event and persons together: 14 to 37 s with 30 million events, on a slow machine. The table of sessions
  does not have these numbers, so all events of the time are read. 7 days take up to 6 s.
- **The first page of web analytics over 30 days takes** about 20 s in such a project until all of its tiles are there, as in v0.1.1, and the digest of 30 days takes 12 s the first time.
- **With 32,000 slow connections of strangers at once, the app used up to 626 of its 768 MB**, more than the 65 % that the test allows, and 1 of 300 requests of others got a 503 and was sent again. No event was lost. v0.1.1 does the same: 582 MB, and 1 of 440 requests.
- Of dragging with the mouse, tests cover moving a tile of a dashboard, making it larger, and undoing that. The rest must be tried by hand.

## Still open

- **OPEN:** two tests in a browser must run again, see [the tests of the web app](#tests-of-the-web-app)
- **OPEN:** the image for x86-64, and a tag. The file for ARM64 is in a draft of a release on GitHub, which only members of the repository see
