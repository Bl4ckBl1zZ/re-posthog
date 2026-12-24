# Report on v0.2.0

**v0.2.0 is not built yet. Nothing in it was compiled, type-checked or tested, neither the server nor the web app.** All of it was written first, by order of the owner, and one round of
building and testing follows. The commit, the images and all results are therefore **OPEN**, as this page marks everything that is still missing.

This page says what is new since [v0.1.1](release-v0.1.1.md), what changes for programs that use the API, and what is not known. What still works in another way than in PostHog is in
[differences.md](differences.md).

## Is it ready?

**No. Do not install it anywhere before the round has passed.** After that, a [backup](operations.md) right before the update is a must: v0.2.0 has 20 new migrations, and v0.1.1 does not start
on a database that has them. The way back is a restore of that backup with the version that made it.

## In short

- **The app now looks and works like PostHog in most places.** 560 flows that differed were found by reading ([the list](ux/README.md)). Most were rewritten, in 15 parts at the same time.
- **Assistants can sign in to `/mcp`** with OAuth, and find most tools under PostHog's names.
- The databases only get more tables and columns. No row of events is touched, and ClickHouse has no new migration.
- **The risk is its size:** about 1,300 files changed, with 163,000 new lines, and no compiler has seen one of them.

## What is new

"Tried" is **OPEN** for every line.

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

## Without a result

**All suites are OPEN**, none has run on v0.2.0:

| Suite | Last result |
|---|---|
| Compiling, types and style, for server and web | Never |
| Server tests, also those for the rights of others, which must know every new address | On v0.1.1 |
| Tests of the web app and of its pages in a browser | On v0.1.1. About half of the tests of the web app are new or were rewritten |
| Tests in a browser on a real server | On v0.1.1: 106 of 106. Many were rewritten for the new pages, only by reading |
| Real SDKs | On v0.1.1: passed |
| Install, update, backup and restore, crashes, load, attacks | On v0.1.1, see [there](release-v0.1.1.md) |
| An assistant that signs in to `/mcp`, and PostHog's own MCP server beside ours (`tools/test/posthog-mcp.ts`) | Never |
| All pictures of the pages | Must be taken again |

## Known limits

Those of [v0.1.1](release-v0.1.1.md#known-limits) stay. In addition:

- **`system.*` works only in the SQL editor and at `/query/`**, not in saved insights, and the check in the editor marks these tables as unknown. A query whose rows from there are more than about 40 kB fails with a hint.
- **35 tools of PostHog's MCP server are missing** though we have the product, or nearly. 1,035 more belong to products that we do not have. [The list](compat/mcp.md) says why.
- An insight cannot be used as a template in another project. A whole dashboard can be copied.
- A browser cannot connect to `/mcp` from another site.
- Metrics of experiments are calculated when somebody asks, so an old run shows today's numbers.
- The picture of a very long dashboard can fail, since browsers limit its size. By reading, not tried.
- Dragging with the mouse is hardly covered by tests, and must be tried by hand.

## Still open

- **OPEN:** the round: compile, make `openapi.json` and `schema.d.ts` again, all suites, new pictures
- **OPEN:** how fast the new pages are with real amounts of data, above all the lists of persons and sessions, the sums of logs, and the trees of traces
- **OPEN:** the images, their sizes and SHA-256, and the commit
