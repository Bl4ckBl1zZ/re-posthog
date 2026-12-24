# Lane `flags`: feature flags, early access, experiments

Branch `ux/flags`. **Nothing here was compiled, type-checked, linted or tested.** It was written and read only. The first run of the
compiler and of the tests is that of the round. The tests were written with the code and have never run either.

**The answers that SDKs get from flags do not change.** What was touched there: `surveys.rs` leaves deleted surveys out of the hosted page.

## Entries

"All five products" is only about flags, early access and experiments here.

| Entry | State | What |
|---|---|---|
| 1, page shortcuts | done | `mod+n` and `mod+f` on the lists |
| 2, way back keeps filters | done | Flags, early access, experiments |
| 3, links between products | done | Flag, experiment, early access feature and survey link to each other |
| 4, bulk actions | done | Tick rows or all that match: copy to projects, tags, archive, delete |
| 5, list filters | done | Creators, tags, excluded tags, runtime, in the address |
| 6, columns and number | done | Creator, last change, sorting, "1-100 of N", pages in the address |
| 7, search finds the experiment | done | Also by its name |
| 8, switch in the row | - | "Better here", kept |
| 9, "turn off and archive" | done | One question with "Disable only" and "Disable and archive" |
| 10, row menu | done | Copy key, insights, survey, view |
| 11, deleting one in use | done | Lists what uses it, with links, and blocks. "Undo" afterwards |
| 12, templates | done | Page with 5 and an empty one |
| 13, project defaults | done | Conditions, persistence, tags required, confirm changes |
| 14, duplicate | done | |
| 15, taken keys | done | While typing, with a link. Renaming asks |
| 16, several projects at once | done | In the form of a new flag |
| 17, wide release | done | Asks, and shows what changes |
| 18, code beside the form | done | And on the overview |
| 19, variants | done | Order, question before removing, "Distribute evenly" |
| 20, payload editor | done | Colours, and errors while typing |
| 21, note on a condition set | done | |
| 22, users and groups in one flag | done | "Target by" for each set |
| 23, stop at the first set | done | With a warning at sets that nobody reaches |
| 24, who matches | done | The number opens the list, the first 100 |
| 25, remote config | done | No audience |
| 26, flag of a running experiment | done | Read-only, with links to the experiment |
| 27, from a flag to the rest | done | Recordings, experiments, feedback, insights |
| 28, description and tags in place | done | |
| 29, same flag in other projects | done | Tab and grid |
| 30, copy to several projects | - | "Better here", kept |
| 31, schedule | done | Form in the tab, change, presets, timeline |
| 32, schedule in the project's time zone | done | |
| 33, single calls | done | Below the charts |
| 34, usage totals | - | "Better here", kept |
| 35, history with values | done | Restores a version. Values are kept only from this update on; encrypted payloads never |
| 36, history of all flags | done | Tab on the list |
| 37, testing with a person | done | Person, time in the past, each condition |
| 38, banners | done | |
| 39, tag suggestions | done | |
| 40, permissions of a flag | **not** | There are no rights for single things in this app (`docs/differences.md`). It needs a decision by the owner, and all lanes |
| 41, who joined and left | partly | Tabs, recordings, column "Waitlist". **No "Email opted-in users"**: it needs workflows, which do not exist here |
| 42, page for each feature | done | View and edit |
| 43, changing the stage | done | "Release" with a question |
| 44, payload | done | |
| 45, assignee, notifications, copy | partly | Assignee and copy are done. **Notifications only explain and link to destinations**: no message is sent when somebody joins |
| 46, creating an experiment | done | Three steps with an address. What was typed survives a reload |
| 47, use an existing flag | done | List, "Use this flag" while typing, `?flag=<key>` |
| 48, recordings of a variant | done | Tab, and a link at each variant of a metric |
| 49, code | done | |
| 50, history | done | On both |
| 51, tabs with an address | done | |
| 52, name and hypothesis | done | In place. Every setting saves alone |
| 53, start or end date | done | |
| 54, launch and resume | done | Launch asks nothing, resume asks |
| 55, ending | done | One dialog |
| 56, conclusion later | done | |
| 57, variants while it runs | partly | Split, rollout, out of the analysis, screenshots, notes. **No preview link**: PostHog's opens its toolbar, which does not exist here |
| 58, metrics | done | Duplicate, other section, order by dragging or menu, breakdowns |
| 59, shared metrics | done | Window with several choices; a page with tags and experiments |
| 60, metric form | done | Recent activity, lower limit, threshold, format |
| 61, all results again | done | One button with progress and time |
| 62, message when significant | done | Mail to chosen members, once for each metric and variant |
| 63, project defaults | done | Tab "Settings" of the list |
| 64, remaining time | done | Plan is saved; list and page show it |
| 65, row menu | done | |
| 66, filters, tags, result | done | Also bulk tags |
| 67, BUG "Frozen" | done | `exposure_frozen` was missing in the list of statuses of `routes.tsx` |
| 68, copy to a project | done | |
| 69, cohort, dashboard, survey | done | No insight for metrics of the kind retention, nor for unusual percentiles |
| 70, problems | - | "Better here", kept |

Of 70 entries 62 are done, 3 partly (41, 45, 57), 1 not (40), and 4 needed nothing (8, 30, 34, 70).

## Compared with PostHog's layout

| Page | Still different |
|---|---|
| List of flags | A switch in the row (entry 8) |
| Flag | No tab "Permissions" |
| Early access feature | "Notifications" is a text with a link |
| List of experiments | Tabs in the same order. No settings "Daily recalculation time" and "Flag cleanup": the server has neither |
| Experiment | No AI summary, notebook, pull request for cleaning up, setup check. The estimate is saved when somebody presses "Save", and not again by itself |
| Metrics of an experiment | One real table for each section, so that screen readers can use it. PostHog draws several. With one primary metric, its details stand below. The preview of a delta over time is under "Details", "Day by day" |
| New experiment | No choice between kinds: experiments without code need the toolbar. No data warehouse |
| Running time | No table of effects and no advice "out of reach". Ratio and retention can be planned only from results |
| Holdouts | A new one starts with 5% and not 100%, on purpose: 100% would keep everybody out |

Not here: AI, notebooks, data warehouse, web experiments, mascot.

## Wanted from others

- **`errors`**: migration `0070` must be there. `record.rs`, `surveys.rs` and the test `deleted_surveys_are_left_out` read `surveys.deleted_at`, and **without 0070 every request for a flag in the management API fails**. The page of a new survey should read `?flag=<id>&variant=<key>`.
- **`shell`**: `FolderOf`, `StarButton` and `useRecent` get the types `feature_flag`, `early_access_feature`, `experiment`.
- **`dashboards`**: `uploadPicture`, `PICTURE_TYPES` and `MOST_BYTES` of `features/dashboards/api` are used for the screenshots.
- **`settings`**: `History` and `Discussion` get the scopes `FeatureFlag`, `EarlyAccessFeature`, `Experiment`. Settings of the environment must keep the `default_*` keys of flags and experiments.
- **`replay`**: `RecordingsFor` with `{ flag, variant }`.

Restoring a survey whose flags were deleted (asked by `errors`) needs no change: a flag is never removed from the table. Its own flags come back
with it, turned off. A linked flag that was deleted meanwhile stays deleted; the survey then shows to nobody until the flag is restored.

## API

New: `feature_flags/` `matching_ids/`, `bulk_update_tags/`, `bulk_archive/`, `bulk_delete/`, `activity/`, `across_projects/`, `<id>/dependent_flags/`,
`<id>/related_insights/`, `<id>/restore_version/`; `early_access_feature/<id>/restore/`. More fields: `surveys` of a flag, `assignee` of a feature,
`notify_user_ids` of an experiment. `openapi.json` and `schema.d.ts` have to be generated again.

`early_access_feature/`: a deleted feature is kept apart in `early_access_features_deleted`, so nothing else has to know about it.

Migrations: `0067_flag_versions.sql`, `0068_experiment_messages.sql`. Both only add, and touch no large table.

## Rows of `docs/differences.md`

- Goes: "An experiment is copied to another project only by the API".
- Stays: rights for each flag, web experiments without code.
- New: history of flags has values only from this update on; no mails to those who joined an early access feature.

## Risks for the first compile

- Rust: the error type of closures (`refused`) in `bulk.rs` and `early.rs`; `#[sqlx(flatten)]` in `across.rs`; lifetimes of `explain` in
  `versions.rs`; `MatchingIds` is the name of a schema in two crates; the SQL with `jsonb_populate_record` for restoring early access features never ran.
- Web: parts of other lanes (`star`, `folders`, `scene`, `discussion`, `recordings-list`, `list-memory`, `zoned`) are there only after the merge.
- Web: `useQueries` with `skipToken` in `answers.ts`; copies of metrics without `uuid`, a rest over a union.
- `MetricsTable` and its neighbours need the table of results inside a `<td>`; labels in the tests are read from the code, not seen.

## Tests

`flags.test.tsx`, `experiments.test.tsx` and `web/e2e/flags.spec.ts` were changed, `web/e2e/experiments.spec.ts` is new. In `tests/e2e/specs`: `experiments.spec.ts`,
`early-access.spec.ts`, and the flag parts of the shared `features.spec.ts`. Rust: `crates/flags/tests/api.rs`, `crates/experiments/tests/api.rs`.
