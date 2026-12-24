# Lane `web`: alerts, subscriptions, web analytics

Branch `ux/web`, entries 61 to 104 of [3-dashboards.md](../3-dashboards.md). **Nothing here was compiled, type-checked or tested**,
neither Rust nor web. The tests were written and not run.

It imports parts of other branches that are not in this one, so it only compiles once they are together: `parts` (`scene`,
`filter-bar`, `app-link`, `shortcuts`, `list-memory`, `stored`, `labels`, new props of `DataTable`), `insights` (`links`),
`replay` (`recording-dialog`, search of the list), `errors` (search of the list), `people` (`person-card`, page `activity/sessions/$sessionId`), `logs` (`logs/alerts/$alertId`).

## Entries

| # | Entry | State | |
|---|---|---|---|
| 61 | See what an alert would have done | done | Chart with limits and how often it would have fired; simulation of detectors over a time that people choose |
| 62 | Choose the series by name | done | Also steps of funnels |
| 63 | Column of an SQL alert | done | Column, row and label by name |
| 64 | Form in steps | done | Monitor, Schedule, Notify, Review. An existing one has tabs |
| 65 | Slack or webhook while creating | done | Saved together with the alert |
| 66 | Switch in the list; row menu | done | |
| 67 | Search, filter and sort | done | By the server, remembered |
| 68 | Quiet times | done | Several periods, shown on a line of the day |
| 69 | Snooze | done | At any time, as before, and also until a chosen time |
| 70 | Start from the alerts page | done | Stays |
| 71 | Message when an alert ends; alerts on logs | done | A switch in the form, off at first. The server sends it for alerts on logs too, and those lead to the form of `logs`. That form still needs the switch, see below |
| 72 | Choose people | done | Members by name, or any address |
| 73 | Slack and Teams | partly | Teams is there. No list of Slack channels: that needs a Slack app of ours. The address of a webhook, as everywhere here |
| 74 | Pictures in the message | partly | Small charts of letters and bars in the tables. No real pictures: there is no browser on the server |
| 75 | Own page and tabs | done | `/subscriptions` and a page for each |
| 76 | Switch, menu, undo | done | |
| 77 | Own message and review | done | Four steps |
| 78 | Back undoes a filter | done | |
| 79 | Remembers the settings | done | For each project, in the browser |
| 80 | Domain selector | done | With suggestions, and a way to add an address |
| 81 | Desktop or mobile | done | |
| 82 | Saved filters | done | On the server; name, text, pin, update, link |
| 83 | Second value, same value | done | |
| 84 | Next level after a click | done | |
| 85 | Rows that did nothing | done | Outbound links, referring URLs, source / medium / campaign, languages, time zones, viewports |
| 86 | Share and reload | done | |
| 87 | Keys | done | `mod+alt+1` to `6` for tabs, `mod+alt+f`, `p`, `m`, `r` |
| 88 | Row to recordings, heatmap, errors | partly | Recordings and errors. No heatmaps: we have none |
| 89 | Recordings and errors on the overview | done | |
| 90 | Open as an insight | done | Not for goals, viewports, previous pages, outbound links and source / medium / campaign: an insight cannot ask that |
| 91 | Interval | done | |
| 92 | Download | done | Copy as CSV, JSON or for Excel, download, all as .zip |
| 93 | Table or graph | done | Sources, devices, paths |
| 94 | Large view | done | More rows by "Load more" |
| 95 | Numbers choose the chart | done | Kept, now in the address. The chart also has PostHog's tabs |
| 96 | Active hours by views | done | |
| 97 | Sorting | done | One for all, in the address, with a note that takes it back |
| 98 | Page reports | done | |
| 99 | Live page as a stream | done | 30 minutes from the server, then each event as it comes; rests in a hidden tab |
| 100 | Filters on the live page | done | Cards move by drag or by buttons |
| 101 | Web vitals at p90 | done | |
| 102 | Click a path in web vitals | done | |
| 103 | Installation health | done | Worked out from the events of 7 days and the settings |
| 104 | List of sessions | done | A row opens the page of the session (lane `people`), a person the card. With the recording |

41 done, 3 partly (73, 74, 88), none left out.

## Pages, compared region by region

PostHog was read in its code, with all flags off. Nothing was looked at in a browser.

- **Alerts**: same columns, filters and row menu. Ours has "New alert" and a filter for one insight or dashboard.
- **Dialog of an alert**: same steps, preview above, two columns, simulation below. Deleting asks, as in PostHog.
- **Subscriptions, list and page**: same tabs, columns, facts and history. No tab and no form for AI prompts, no size of pictures, no AI summary.
- **Web analytics**: header, tabs, bar of filters, order and width of tiles are the same. Still different: numbers can be pressed; "Sessions" is a tab of its own; map of regions, bots and focus mode are behind flags there.
- **Web vitals**: four cards, text beside the chart, three columns. The cards look at the whole time of the page, PostHog at its last day.
- **Page reports**: same sections. "Time on page" is behind a flag there and missing here. The picker offers the 1,000 most common pages, and any address can be typed.
- **Live**: same numbers and cards. No banner for feedback. If only the server can check a filter (people, sessions, cohorts, larger than), the numbers are asked for every 30 seconds and there is no list of events.
- **Installation Health**: same sections. No links to PostHog's documents. "Path cleaning" is missing, as its suggestions come from AI. The reverse proxy counts as set up when the SDK sends to an address of its own, which it does with any server of ours.
- **Session attribution**: moved from the tabs to the panel at the right, as in PostHog.
- "Customize channel types" is missing: the project has no such setting. The button for a survey in a row is left out.

`useRecent` is not called: PostHog does not note alerts and subscriptions as recent, and `app/kinds.ts` has no kind for them.

## Wanted from others

- `logs`: a switch "Tell me when it is over" in the form of an alert, saved as `config.notify_on_end`. The form keeps the key already, and the server does the rest. Links to `/alerts?alert=` of such alerts go to your page now.
- `insights`: the mock answers every `TrendsQuery` and `RetentionQuery`, also those of other features, and `testing/query.ts` refuses two answers. It should skip queries whose `tags.productKey` is set. Until then the mock of web analytics comes before it.
- `parts`: `useListMemory` forgets everything when the open page is pressed again in the sidebar, as the address is empty then. A wide `Dialog` (100rem) would replace `web-analytics/wide-dialog.tsx` and that of `errors`.
- `insights`, `dashboards`: `AlertButton` and `SubscriptionButton` in the place of `MessagesMenu`, which can go once nobody uses it.

## API

After the merge `web/openapi.json` must be made again. The pages use `request()` with own types.

- New: `GET, POST web_analytics_filter_presets/`, `GET, PATCH, DELETE web_analytics_filter_presets/{short_id}/` (scope `insight`).
- `alerts/`: `destinations` when creating; list with `dashboard`, `created_by`, `order`, and `search` also in names of insights; `config.notify_on_end`; simulation with `date_from`, `interval` and `breakdown_results`; `detector_config.preprocessing.smooth_n`, `window` up to 1,000.
- Webhooks of alerts get `$insight_alert_resolved` when one ends.
- `subscriptions/`: `target_type` `teams`, `message`; list with `resource_type`, `created_by`, `order`; deliveries with `status`.
- Migration `0061_messages.sql`.

## Rows of `docs/differences.md`

- Go: "Web analytics has no saved filters".
- Change: "Alerts tell by … and not when one ends" (they do, if switched on). "Alerts on logs …": "No message when one ends" goes once `logs` has the switch. "Slack is the address of an incoming webhook": Teams too for subscriptions. "Subscriptions send tables and no pictures": now with bars and small charts of letters.
- New: no "Customize channel types". Live page: filters on people, sessions and cohorts ask every 30 seconds. Web vitals: the cards look at the whole time.

## Likely to break when compiled

- Rust: queries are not checked against the database. Look at the `CASE $6 … ORDER BY` of the lists, the numbers of `bind`, and `insights::short_id`, which is public now. `crates/product/src/lib.rs` and `insights.rs` are also changed by `dashboards` and `insights`.
- Types of links: `linkOptions` in `row-links.tsx` with the searches of `replay` and `errors`; `navigate` and `Link` with one of several addresses in `layout.tsx`.
- `exactOptionalPropertyTypes` with props that are passed on (`LargeView`, `SingleTile`, `Combobox`).
- Tests that look for names of buttons and tables. Those of the live page depend on timers of 1 and 5 seconds.
- `mock.ts` of web analytics sets `queryAnswers(world).kinds`. A test of another feature that sets the same kind later is not affected.
