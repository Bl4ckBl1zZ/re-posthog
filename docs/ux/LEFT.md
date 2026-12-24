# What is still not fully done

Of the 516 flows of [README.md](README.md) that differed from PostHog, 466 are done. Each of the 50 others has one line here, with the number of the file of its area.
**Owner**: it needs a whole product or a decision first. **Limit**: a reason in the server or outside of the app. **Choice**: other than PostHog on purpose.
**Small**: nothing stands in the way, it was only not built. Checked against the code on 2026-12-24.

## 1-shell

| # | What is missing | Why |
|---|---|---|
| 7 | The box on Home that asks the assistant | Owner: assistant. Everything else of an own home page is there |
| 14 | A mail about exposed keys | Limit: nothing here looks for keys on the internet |
| 15 | Links to documentation, status page and changelog; a page of exports | Limit: those are PostHog's own. Files are made at once, so there is no list of them |
| 23 | Passkeys, Google, GitHub, SSO | Owner |
| 30 | Settings for data attributes, own bots, bounce rate, person "last seen", time of recalculation and smallest effect of experiments, usual look of surveys | Limit: the server does not use such values, so the switches would do nothing |
| 35 | Expiry, "Created by" and "Last rolled" of the keys of a project | Small: the server has it from v0.2.2 on, only the page is missing: [status/next.md](status/next.md) |
| 39 | The activity log as an Excel file, and sending it to a destination | Small (Excel); owner (sending, a new kind of source) |

## 2-insights

| # | What is missing | Why |
|---|---|---|
| 85 | Joins and computed columns from the menu of a table | Owner: data warehouse |
| 94 | Saved views, sources, metrics, endpoints | Owner: data warehouse |
| 95 | Goal lines and forms of dates on horizontal bars; several columns as groups; pies group what comes after the largest parts | Small |

## 3-dashboards

| # | What is missing | Why |
|---|---|---|
| 13 | "Filter by this" for cohorts, ranges of numbers, cleaned addresses and rows of SQL | Limit: no simple condition stands for them |
| 17 | One box that shows the formatting of a text tile | Small to medium: it is Markdown with buttons, keys and a preview |
| 28 | A notebook from a dashboard | Owner: notebooks. Copying to another project is done |
| 40 | Tiles that fill in PostHog's order | Choice: two queries at a time, for small servers |
| 73 | A list of Slack channels | Limit: needs a Slack app of ours. The address of a webhook works |
| 74 | Pictures in mails and messages of subscriptions | Limit: no browser on the server. Tables with small charts of letters instead |
| 88 | From a row to a heatmap | Owner: heatmaps. Recordings and errors are done |

## 4-people-replay

| # | What is missing | Why |
|---|---|---|
| 9 | Filter recordings by mouse activity | Small: the server has it from v0.2.2 on, only the page is missing: [status/next.md](status/next.md) |
| 28 | Clips, GIF and MP4 of a recording | Limit: no browser on the server. Picture and JSON are done |
| 31 | Summaries of recordings by AI | Owner: assistant |
| 32 | An issue in GitHub or Linear from a recording | Limit: no such connection |
| 65 | Old and new values in the history of a person | Choice: more people can read the history than the properties |
| 96 | Pictures on the page of an event | Agreed: left out |
| 106 | A key for "new" on the lists of persons and events | Nothing is made by hand there. `f` for the filter is done |

## 5-flags-errors

| # | What is missing | Why |
|---|---|---|
| 40 | Permissions of a single flag | Owner: there are no rights for single things in the app |
| 41 | A mail to those who joined an early access feature | Owner: workflows |
| 45 | A message when somebody joins an early access feature | Owner: workflows. The page leads to a destination that does it |
| 57 | A preview link for a variant | Owner: toolbar |
| 89 | Summary of survey answers by AI | Owner: assistant |
| 93 | Console messages in the timeline of an exception | Limit: they are only in the files of recordings |
| 103 | The switch for autocapture among the settings of errors | Small: a button leads to it |
| 117 | New tickets in GitHub, Linear and the like; summary by AI | Limit: no such connection; owner: assistant. Links to tickets are done |
| 118 | Assign an issue to a role | Owner: there are no roles in the app |

## 6-logs-ai-rest

| # | What is missing | Why |
|---|---|---|
| 32 | Metrics made from logs | Owner: metrics are a product of their own |
| 44 | Two flame graphs beside each other | Small to medium: a table with the changes is there |
| 60 | The order in which tools are called | Small: the server has it from v0.2.2 on, only the page is missing: [status/next.md](status/next.md) |
| 64 | Evaluations | Owner |
| 65 | Playground | Owner |
| 66 | Clusters | Owner: needs a model that groups texts |
| 67 | Sentiment and human reviews | Owner: parts of evaluations |
| 75 | Transformations | Owner |
| 77 | Sources, web scripts, managed migrations | Owner |
| 83 | The number of events that filters left out of a destination | Limit: every event would have to be counted for every destination |
| 84 | Inputs and logs of a delivery; a range of the chart by dragging | Choice (each event would be stored again); small (dragging) |
| 85 | Another content for each event; "until N events" | Small: the server has it from v0.2.2 on, only the page is missing: [status/next.md](status/next.md) |
| 87 | Batch exports of persons and sessions; other places than S3; the tab "Logs" | Owner: large |
| 88 | Slack by signing in | Limit: needs a Slack app of ours |
| 89 | The page of revenue | Owner: revenue analytics |

## Not counted above

- 35 tools of PostHog's MCP server for things that nearly exist here: [compat/mcp.md](../compat/mcp.md) says for each why not. `system.*` does not work in saved insights.
- Differences in the layout of single pages stand in the files of [status](status), under "Compared with PostHog's layout".
