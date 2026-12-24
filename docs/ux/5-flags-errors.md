# UX flow differences: flags, early access, experiments, surveys, error tracking

Read from code only, on 2026-12-24. Nothing was run, built or tested, and no repo was changed.

**Paths.** Ours are below `C:\Users\user\.t3\projects\re-posthog\web\src\features\`, or below `web\src\` for `app/` and `components`, or from the root of the repo for `crates/`. PostHog's are below `C:\Users\user\rewrite\ref\posthog\`:

- `FF/` is `frontend/src/scenes/feature-flags/`
- `PF/` is `products/feature_flags/frontend/`
- `EA/` is `products/early_access_features/frontend/`
- `EXP/` is `frontend/src/scenes/experiments/`
- `EXP2/` is `products/experiments/frontend/`
- `SU/` is `frontend/src/scenes/surveys/`
- `ER/` is `products/error_tracking/frontend/`

"(about)" marks line numbers that are close, not exact. A path without a line, or with a component name, means that the whole file or component is the evidence. KNOWN means that docs/differences.md names it.

## Counts

| Kind | HIGH | MEDIUM | LOW | All |
|---|---|---|---|---|
| MISSING | 9 | 35 | 32 | 76 |
| DIFFERENT FLOW | 3 | 11 | 20 | 34 |
| DIFFERENT DEFAULT | 0 | 0 | 2 | 2 |
| BETTER HERE | 0 | 2 | 4 | 6 |
| All | 12 | 48 | 58 | 118 |

KNOWN: 7. NEW: 111.


## All five products

### 1. Page shortcuts: new and filter

- **In PostHog:** On the lists of flags, experiments and surveys, mod+N makes a new one. On experiments mod+F goes to the filter.
- **Here:** The app has only Ctrl/Cmd+K, and keys in the replay player.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** frontend/src/lib/components/Shortcuts/shortcuts.ts:16,23; FF/FeatureFlags.tsx:960; EXP2/scenes/ExperimentsScene.tsx:137,783; SU/Surveys.tsx:54
- **Evidence, ours:** app/shell.tsx:39
- **Status:** NEW

### 2. Going back to a list keeps its filters

- **In PostHog:** Flags: the list puts its filters in the address of the flag, and the way back restores them. Errors: status, order, assignee and severity are stored in the browser as well.
- **Here:** The back link of a flag, experiment, survey or issue opens the bare list. Search, status and time are gone. Only the Back button of the browser keeps them.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** HIGH
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlags.tsx:518-523; FF/featureFlagLogic.ts:4745-4756; ER/components/IssueQueryOptions/issueQueryOptionsLogic.ts:241-275
- **Evidence, ours:** flags/edit-page.tsx:18-24; experiments/detail-page.tsx:107; surveys/survey-page.tsx:49; errors/issue-page.tsx:94-97
- **Status:** NEW

### 3. Links between the products

- **In PostHog:** The flag of an experiment, the experiments of a flag, and the flag of a survey are links.
- **Here:** All three are plain text. You copy the key, open the other list and search. The ids are known.
- **Kind:** MISSING
- **A daily user notices:** HIGH
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP2/components/ExperimentMetaBar/ExperimentMetaBar.tsx:115-135 (about); FF/FeatureFlagExperimentsTab.tsx
- **Evidence, ours:** experiments/detail-page.tsx:132-134; flags/flag-page.tsx:228-233; surveys/survey-page.tsx:136
- **Status:** NEW


## Feature flags

### 4. Bulk actions in the list

- **In PostHog:** Tick rows (or all that match), then copy to projects, change tags, archive or delete.
- **Here:** No tick boxes. Each flag is done alone through its row menu.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend; backend for "all that match"
- **Evidence, PostHog:** FF/FeatureFlags.tsx:742-890; FF/BulkCopyFlagsModal.tsx
- **Evidence, ours:** flags/flags-page.tsx:77-121,161-199
- **Status:** NEW

### 5. Filters of the list

- **In PostHog:** Filters for creator (several), tags (several), excluded tags and runtime, next to state and type.
- **Here:** Search, state and type. One tag, only by clicking a tag in a row. The API knows creator, runtime and several tags already, not excluded tags.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only (backend too for excluded tags)
- **Evidence, PostHog:** FF/FeatureFlagFilters.tsx:154-232
- **Evidence, ours:** flags/flags-page.tsx:104-110,141-159; crates/flags/src/api.rs:236-242
- **Status:** NEW

### 6. Columns, sorting and number of results

- **In PostHog:** Creator and last change are columns. Status and dates sort. "1-100 of N flags", with pages in the address.
- **Here:** No creator, last change or total. Only key and creation date sort. "Load more", which a reload forgets.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlags.tsx:505,592-649,716-741
- **Evidence, ours:** flags/flags-page.tsx:161-199
- **Status:** NEW

### 7. Search also finds the experiment

- **In PostHog:** Search looks at key, name and experiment keys.
- **Here:** Search looks at key and description.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend and backend
- **Evidence, PostHog:** FF/FeatureFlags.tsx:470
- **Evidence, ours:** flags/flags-page.tsx:136
- **Status:** NEW

### 8. Switch in the row

- **In PostHog:** Row menu, then Enable or Disable, then confirm.
- **Here:** A switch in the row and in the header, then confirm. One step less.
- **Kind:** BETTER HERE
- **A daily user notices:** MEDIUM
- **Effort:** - (nothing to do)
- **Evidence, PostHog:** FF/FeatureFlags.tsx:346-367
- **Evidence, ours:** flags/flags-page.tsx:242-291
- **Status:** NEW

### 9. "Turn off and archive" does not ask

- **In PostHog:** Turning off asks, and offers "Disable only" or "Disable and archive".
- **Here:** The menu item "Turn off and archive" turns off a live flag at once, without a question. The plain switch does ask.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/featureFlagDisableDialog.tsx:50-75
- **Evidence, ours:** flags/flags-page.tsx:327-336
- **Status:** NEW

### 10. Row menu

- **In PostHog:** Also: copy key, try out in insights, create survey, view.
- **Here:** Edit, duplicate, archive, delete. Copy key only on the page of the flag.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlags.tsx:224-337
- **Evidence, ours:** flags/flags-page.tsx:316-339; flags/flag-page.tsx:57
- **Status:** NEW

### 11. Deleting a flag that is in use

- **In PostHog:** The dialog lists what uses the flag, with links (early access, running experiment, survey, recordings, other flags), and blocks. After deleting there is an Undo toast.
- **Here:** A plain question. The server refuses only for early access features and flags that depend on it, and that shows as an error text. No warning found for a running experiment or survey. No Undo in the toast; restore through the "Deleted" filter.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** FF/featureFlagDeleteDialog.tsx:20-103; FF/FeatureFlags.tsx:420
- **Evidence, ours:** flags/flags-page.tsx:316-339; crates/flags/src/edit.rs:448-453,629-635
- **Status:** NEW

### 12. Templates

- **In PostHog:** "New" opens a page with 5 templates and an empty one, and its arrow lists them with remote config and experiment. A template fills in rollout, conditions and variants.
- **Here:** "New flag" opens the empty form with a choice of type.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** PF/FeatureFlagTemplatesScene.tsx; FF/NewFeatureFlagMenu.tsx:127-180; FF/featureFlagLogic.ts:6178-6270
- **Evidence, ours:** flags/flag-form.tsx:20-24,96-98
- **Status:** NEW

### 13. Project defaults for new flags

- **In PostHog:** Settings hold default release conditions, default persistence, "tags required" and "confirm changes". New flags start with them.
- **Here:** No such settings.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** FF/FeatureFlagSettings.tsx:51,137; FF/DefaultReleaseConditions.tsx; FF/featureFlagLogic.ts:2962
- **Evidence, ours:** settings/ (searched, none); flags/model.ts (newForm)
- **Status:** NEW

### 14. Duplicate

- **In PostHog:** The copy has no key, you type one. It stays on as the original.
- **Here:** The key gets "-copy" and the copy is off. Safer and quicker.
- **Kind:** DIFFERENT DEFAULT
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/featureFlagLogic.ts:3739-3745
- **Evidence, ours:** flags/edit-page.tsx:41-43
- **Status:** NEW

### 15. Taken keys show while typing

- **In PostHog:** While you type, it tells that the key exists, with a link to that flag. Renaming a key asks on save.
- **Here:** The error comes on save. A rename has only a hint.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagForm.tsx:496-533; FF/featureFlagLogic.ts:5647
- **Evidence, ours:** flags/flag-form.tsx:48,80-84
- **Status:** NEW

### 16. Create in several projects at once

- **In PostHog:** The form of a new flag has "Also create in these projects".
- **Here:** Save first, then "Copy to project".
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagForm.tsx:588-617
- **Evidence, ours:** flags/flag-page.tsx:240-302
- **Status:** NEW

### 17. A question before a wide release

- **In PostHog:** Saving asks if the flag would go to everybody, or if other flags depend on it.
- **Here:** Saves at once.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/featureFlagLogic.ts:3650-3680
- **Evidence, ours:** flags/flag-form.tsx:56-60
- **Status:** NEW

### 18. Code beside the form

- **In PostHog:** "Show implementation" while creating, and code on the overview.
- **Here:** Code only on its own tab, after the flag is saved.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagForm.tsx:1215-1238; FF/FeatureFlagOverview.tsx:321
- **Evidence, ours:** flags/flag-page.tsx:94
- **Status:** NEW

### 19. Variants: order, removing, shares

- **In PostHog:** Drag or move variants, a question before removing one. Shares change with "distribute evenly".
- **Here:** No reordering, removes without asking. Adding a variant splits all shares anew, also those set by hand.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagForm.tsx:100-162,1004-1030
- **Evidence, ours:** flags/flag-form.tsx:263-325
- **Status:** NEW

### 20. Payload editor

- **In PostHog:** An editor for JSON, with colours and errors while typing.
- **Here:** A plain text field. Errors on save.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagForm.tsx (JSONEditorInput)
- **Evidence, ours:** flags/flag-form.tsx:127,294
- **Status:** NEW

### 21. Note on each condition set

- **In PostHog:** Each condition set has a description you can write in the form.
- **Here:** A description is shown on the page, but cannot be written or changed.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagReleaseConditionsCollapsible.tsx:588
- **Evidence, ours:** flags/flag-page.tsx:149; flags/conditions.tsx
- **Status:** NEW

### 22. Users and groups in one flag

- **In PostHog:** Each condition set has its own "Target by": user or a kind of group.
- **Here:** One choice for the whole flag. Copied mixed flags are kept.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** FF/FeatureFlagReleaseConditionsCollapsible.tsx:601
- **Evidence, ours:** flags/flag-form.tsx:155-177
- **Status:** NEW

### 23. Stop at the first set that matches

- **In PostHog:** A box "Stop evaluation at first matching condition set", and a warning at sets that can never be reached.
- **Here:** No box and no warning. The server already obeys the setting (early_exit).
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagReleaseConditionsCollapsible.tsx:330,1122
- **Evidence, ours:** flags/conditions.tsx; crates/flags/src/evaluate.rs:450
- **Status:** NEW

### 24. Who matches a condition

- **In PostHog:** The number of matching users opens the list of these people.
- **Here:** Only the number.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagReleaseConditionsCollapsible.tsx (MatchingActorsLink)
- **Evidence, ours:** flags/conditions.tsx
- **Status:** NEW

### 25. Remote config has no audience

- **In PostHog:** The form hides release conditions for remote config.
- **Here:** "Who gets it" stays visible and can be changed.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagForm.tsx:1168
- **Evidence, ours:** flags/flag-form.tsx:153
- **Status:** NEW

### 26. Flag of a running experiment

- **In PostHog:** Conditions are read-only with a link to the experiment, and variants say who manages them.
- **Here:** A warning, and everything stays editable. A change can spoil the experiment.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagForm.tsx:1171-1187; FF/FeatureFlagOverview.tsx:270-306
- **Evidence, ours:** flags/flag-form.tsx:67-69
- **Status:** NEW

### 27. From a flag to the rest

- **In PostHog:** Buttons and tabs for recordings of people with the flag, experiments (also: make one from this flag), user feedback and recent insights.
- **Here:** Only the name of a linked experiment, and insights through the usage chart.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** FF/FeatureFlagOverview.tsx:219-230; FF/FeatureFlagExperimentsTab.tsx; FF/FeatureFlag.tsx:426-436
- **Evidence, ours:** flags/flag-page.tsx:88-96,228-233
- **Status:** NEW

### 28. Change description and tags on the page

- **In PostHog:** Click the description or tags, type, and it saves when you leave the field.
- **Here:** Open Edit, a page of its own, then Save.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlag.tsx:463-483,800 (about)
- **Evidence, ours:** flags/flag-page.tsx:64-71
- **Status:** NEW

### 29. The same flag in other projects

- **In PostHog:** Tab "Projects" shows the state of the flag in every project, with copying, dependencies, and a schedule. The list has a grid of flags by project.
- **Here:** Only a dialog to copy. It does not show whether the flag exists or is on elsewhere, and does not take dependencies along.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** L, frontend and backend
- **Evidence, PostHog:** FF/FeatureFlagProjects.tsx:51-389
- **Evidence, ours:** flags/flag-page.tsx:240-302
- **Status:** KNOWN in part ("A flag belongs to one environment")

### 30. Copy one flag to several projects

- **In PostHog:** The tab copies to a project that you choose.
- **Here:** The dialog takes several targets, and the copies start off.
- **Kind:** BETTER HERE
- **A daily user notices:** LOW
- **Effort:** - (nothing to do)
- **Evidence, PostHog:** FF/FeatureFlagProjects.tsx:51-389
- **Evidence, ours:** flags/flag-page.tsx:240-302
- **Status:** NEW

### 31. Schedule: change and pairs

- **In PostHog:** A form in the tab. A planned change can be edited. Presets make pairs (business hours, weekdays, on and off). A timeline shows what comes next.
- **Here:** A dialog. No editing: delete it and make a new one. No pairs, no timeline.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend; backend for editing
- **Evidence, PostHog:** FF/FeatureFlagSchedule.tsx:640-800; FF/ScheduleTimeline.tsx
- **Evidence, ours:** flags/schedule.tsx:207-356
- **Status:** NEW

### 32. Schedule: time zone

- **In PostHog:** Times are in the time zone of the project.
- **Here:** Times are in the time zone of the browser, prefilled one hour from now.
- **Kind:** DIFFERENT DEFAULT
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagSchedule.tsx:640-800
- **Evidence, ours:** flags/schedule.tsx:207-356
- **Status:** NEW

### 33. Usage: the single calls

- **In PostHog:** A log of calls with person and value under the charts.
- **Here:** A chart and totals. No list of calls, and the time range is lost on reload.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlag.tsx:890-998
- **Evidence, ours:** flags/usage.tsx
- **Status:** NEW

### 34. Usage: totals for each result

- **In PostHog:** Charts only.
- **Here:** A table with calls for each result, on the first look.
- **Kind:** BETTER HERE
- **A daily user notices:** LOW
- **Effort:** - (nothing to do)
- **Evidence, PostHog:** FF/FeatureFlag.tsx:890-998
- **Evidence, ours:** flags/usage.tsx
- **Status:** NEW

### 35. History: what changed, and going back

- **In PostHog:** Each entry shows old and new values. For conditions, a button restores that version.
- **Here:** Only the names of the changed fields: "The values themselves are not kept". No going back.
- **Kind:** MISSING
- **A daily user notices:** HIGH
- **Effort:** L, frontend and backend
- **Evidence, PostHog:** FF/FeatureFlag.tsx:400-419; FF/restoreVersion/FeatureFlagRestoreVersionButton.tsx
- **Evidence, ours:** flags/history.tsx:14-34,47
- **Status:** NEW

### 36. History of all flags

- **In PostHog:** The list has a History tab.
- **Here:** No page. The API route exists.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlags.tsx:1019
- **Evidence, ours:** crates/flags/src/api.rs:538
- **Status:** NEW

### 37. Testing with a person

- **In PostHog:** Search a person, choose a time in the past, see every condition, and compare ids.
- **Here:** Paste a distinct ID. You get value, reason and number of the condition.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** FF/FeatureFlagTestingTab.tsx:134-432
- **Evidence, ours:** flags/test-flag.tsx
- **Status:** NEW

### 38. Banners on the page

- **In PostHog:** A stale flag says why and what to do. Archived and deleted flags have a button to bring them back.
- **Here:** Small badges. The action is in the menu.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlagStaleBanner.tsx
- **Evidence, ours:** flags/flags-page.tsx:245-265
- **Status:** NEW

### 39. Tag suggestions

- **In PostHog:** The tag field suggests tags in use.
- **Here:** It suggests nothing, so typing errors make new tags.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** FF/FeatureFlag.tsx:463-483
- **Evidence, ours:** flags/flag-form.tsx:90
- **Status:** NEW

### 40. Permissions of a flag

- **In PostHog:** Tab "Permissions".
- **Here:** None. There are no roles.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** L, frontend and backend
- **Evidence, PostHog:** FF/FeatureFlag.tsx:421
- **Evidence, ours:** -
- **Status:** KNOWN


## Early access features

### 41. Who joined and who left

- **In PostHog:** Tabs "Opted-In Users (N)" and "Opted-Out Users (N)" with people, their recordings, and e-mail to them. The list has a Waitlist column.
- **Here:** No numbers and no people.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** EA/EarlyAccessFeature.tsx:903-926; EA/EarlyAccessFeatures.tsx:165
- **Evidence, ours:** flags/early-page.tsx:87-135,244-290
- **Status:** NEW

### 42. A page for each feature

- **In PostHog:** Each has an address with view and edit mode.
- **Here:** A panel beside the list. It opens only if the feature is in the loaded rows, and unsaved text goes without a question.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** EA/EarlyAccessFeature.tsx:240-420
- **Evidence, ours:** flags/early-page.tsx:71,135,244
- **Status:** NEW

### 43. Changing the stage

- **In PostHog:** A "Release" button lists the next stages and says what each does. General availability asks first, with a choice to give it to everybody, and is final.
- **Here:** A field in the form, with Save. "Released" has the same choice to give it to everybody, but no question. It can go back at any time, also from released.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** EA/EarlyAccessFeature.tsx:360-410,595-607; EA/earlyAccessFeatureLogic.ts:614-628
- **Evidence, ours:** flags/early-page.tsx:247-250,283
- **Status:** NEW

### 44. Payload

- **In PostHog:** A JSON payload on the feature.
- **Here:** No field. The API takes it.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** EA/EarlyAccessFeature.tsx:747-776
- **Evidence, ours:** crates/flags/src/early.rs:55,74,94
- **Status:** NEW

### 45. Assignee, notifications, copy to a project

- **In PostHog:** All three are on the page.
- **Here:** None of them.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** EA/EarlyAccessFeature.tsx:263,491,788
- **Evidence, ours:** flags/early-page.tsx:244-290
- **Status:** NEW


## Experiments

### 46. Creating one

- **In PostHog:** Three steps: about, variants, analytics (who counts, metrics). The step survives a reload. Save as draft at the end.
- **Here:** One short page, then the draft opens. Metrics, exposure and holdout are added there. Fewer steps to a draft, but metrics are a separate job afterwards, and leaving the page loses the text without a question.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP/ExperimentWizard/ExperimentWizard.tsx:28-100; EXP/ExperimentWizard/experimentWizardLogic.ts:42,498
- **Evidence, ours:** experiments/new-page.tsx:25-94
- **Status:** NEW

### 47. Use an existing flag

- **In PostHog:** Choose a flag from a list, or type a key and get "Use this flag".
- **Here:** Only a text field for the key. No list and no check while typing.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP/ExperimentWizard/steps/AboutStep.tsx
- **Evidence, ours:** experiments/new-page.tsx:80
- **Status:** NEW

### 48. Recordings of a variant

- **In PostHog:** Tab "Recordings" with a choice of variant, and a button at each metric.
- **Here:** No way from an experiment to recordings. You build the filter by hand in replay.
- **Kind:** MISSING
- **A daily user notices:** HIGH
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP/ExperimentView/ExperimentView.tsx:192
- **Evidence, ours:** experiments/detail-page.tsx:71-165
- **Status:** NEW

### 49. Code for the experiment

- **In PostHog:** Tab "Code" with ready code for each SDK.
- **Here:** None. The code tab of the flag has it, but there is no link to the flag.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP/ExperimentView/ExperimentView.tsx:190
- **Evidence, ours:** experiments/detail-page.tsx:71-165; flags/code.tsx
- **Status:** NEW

### 50. History

- **In PostHog:** Tab "History" on the experiment and on the list.
- **Here:** None. The API route exists.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP/ExperimentView/ExperimentView.tsx:195; EXP2/scenes/ExperimentsScene.tsx:840
- **Evidence, ours:** crates/experiments/src/http.rs:71
- **Status:** NEW

### 51. Tabs with an address

- **In PostHog:** Tabs for metrics, settings, code, variants, recordings, history, each with an address.
- **Here:** One long page and a settings dialog.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP/ExperimentView/ExperimentView.tsx:168-196
- **Evidence, ours:** experiments/detail-page.tsx:104-165
- **Status:** NEW

### 52. Name and hypothesis

- **In PostHog:** Click and type on the page. Each setting saves alone.
- **Here:** Open the settings dialog, change, Save. Closing it loses changes without a question.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP/ExperimentView/
- **Evidence, ours:** experiments/settings-dialog.tsx:25-95
- **Status:** NEW

### 53. Move start or end date

- **In PostHog:** Click the date in the header, with a question.
- **Here:** Dates are text. The API takes a new start date.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP2/components/ExperimentMetaBar/ExperimentDateRange.tsx
- **Evidence, ours:** experiments/detail-page.tsx:138-139; crates/experiments/src/change.rs:64,982
- **Status:** NEW

### 54. Launch and resume

- **In PostHog:** Launch starts at once. Resume asks.
- **Here:** Launch asks. Resume starts at once.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP/experimentLogic.tsx:1740
- **Evidence, ours:** experiments/lifecycle.tsx:105-113
- **Status:** NEW

### 55. Ending

- **In PostHog:** One dialog: a conclusion that you must give, the variant to keep, and for whom.
- **Here:** Two buttons, "End" and "Ship a variant". The conclusion may stay empty, and shipping preselects the second variant.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP/ExperimentView/ExperimentModals.tsx:200-430
- **Evidence, ours:** experiments/lifecycle.tsx:60-69,158-173,223-267
- **Status:** NEW

### 56. Change the conclusion later

- **In PostHog:** "Edit conclusion" after the end.
- **Here:** Not possible on the page, except by shipping or a reset.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP/ExperimentView/ExperimentModals.tsx (EditConclusionModal)
- **Evidence, ours:** experiments/detail-page.tsx:141; experiments/lifecycle.tsx:158-173
- **Status:** NEW

### 57. Variants while it runs

- **In PostHog:** Change split and rollout, leave a variant out of the analysis, add screenshots, open a preview link.
- **Here:** Variants and rollout can only be changed in the draft. Leaving a variant out is in the API type, not on the page.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP/ExperimentView/DistributionTable.tsx:60-310; EXP/ExperimentView/ReleaseConditionsTable.tsx
- **Evidence, ours:** experiments/settings-dialog.tsx:84-102; experiments/api.ts (excluded_variants)
- **Status:** NEW

### 58. Metrics: what you can do with one

- **In PostHog:** Duplicate, move between primary and secondary, reorder, add a breakdown, all on the metric.
- **Here:** Edit and remove. To move a metric, remove it and make it again.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP/MetricsView/shared/MetricHeader.tsx:80-310
- **Evidence, ours:** experiments/metric-results.tsx:36-45
- **Status:** NEW

### 59. Shared metrics

- **In PostHog:** A window with search and several choices. A shared metric has a page with tags and the experiments that use it.
- **Here:** A plain menu without search. From the experiment it can only be removed, and the list shows only how many use it.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP/SharedMetrics/
- **Evidence, ours:** experiments/detail-page.tsx:216-231; experiments/shared-metrics.tsx
- **Status:** NEW

### 60. Metric form: does data arrive?

- **In PostHog:** The form shows recent activity of the event, and has a lower limit, threshold and value format.
- **Here:** None of these.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP/ExperimentForm/MetricsPanel/MetricRecentActivity.tsx
- **Evidence, ours:** experiments/metric-dialog.tsx:64-312
- **Status:** NEW

### 61. Calculate all results again

- **In PostHog:** One button for all metrics, with progress and the time of the last run.
- **Here:** A refresh button at each metric.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP2/components/ExperimentMetaBar/ExperimentRefreshButton.tsx; EXP/MetricsView/shared/RecalculationStatus.tsx
- **Evidence, ours:** components (QueryView):72-82; experiments/metric-results.tsx:70-111
- **Status:** NEW

### 62. Message when a result is significant

- **In PostHog:** Settings have notifications for it.
- **Here:** None.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** EXP/ExperimentView/SettingsTab.tsx
- **Evidence, ours:** experiments/settings-dialog.tsx
- **Status:** NEW

### 63. Project defaults

- **In PostHog:** Default method, certainty, CUPED and others in the settings.
- **Here:** Each experiment is set by itself.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** frontend/src/scenes/settings/SettingsMap.tsx:1105-1200
- **Evidence, ours:** experiments/settings-dialog.tsx:145-192
- **Status:** NEW

### 64. Remaining time

- **In PostHog:** The plan is saved. List and header show the time left.
- **Here:** "How long to run" calculates and forgets it.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** EXP2/scenes/ExperimentsScene.tsx:361-402
- **Evidence, ours:** experiments/planning.tsx
- **Status:** NEW

### 65. List: row menu

- **In PostHog:** View, duplicate, copy, archive, delete in the row.
- **Here:** No menu. Open each experiment first.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP2/scenes/ExperimentsScene.tsx:450-560 (about)
- **Evidence, ours:** experiments/list-page.tsx:62-150
- **Status:** NEW

### 66. List: filters, tags, result

- **In PostHog:** Filters for creator and tags. Columns for tags, duration and result. Bulk tags.
- **Here:** Search and status. No tags at all, and the result is not in the list.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend; the backend has tags already
- **Evidence, PostHog:** EXP2/scenes/ExperimentsScene.tsx:140-240,332,428,628
- **Evidence, ours:** experiments/list-page.tsx:62-150; crates/experiments/src/http.rs:37-38
- **Status:** NEW

### 67. BUG: the status "Frozen" does not filter

- **In PostHog:** "Exposure frozen" filters the list.
- **Here:** You can choose it, but the address does not allow the value, so it is dropped and the list shows every status.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP2/scenes/ExperimentsScene.tsx:169
- **Evidence, ours:** experiments/list-page.tsx:56,112; experiments/routes.tsx:20
- **Status:** NEW

### 68. Copy to another project

- **In PostHog:** In the menu.
- **Here:** Only by API.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** EXP2/scenes/ExperimentsScene.tsx:450-560 (about)
- **Evidence, ours:** crates/experiments/src/http.rs (copy_to_project)
- **Status:** KNOWN

### 69. Cohort, dashboard or survey from an experiment

- **In PostHog:** Menu items make them.
- **Here:** None.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** EXP/ExperimentView/
- **Evidence, ours:** experiments/lifecycle.tsx:60-173
- **Status:** NEW

### 70. Problems with an experiment

- **In PostHog:** The health tab is behind a feature flag.
- **Here:** Findings show as banners for everybody.
- **Kind:** BETTER HERE
- **A daily user notices:** MEDIUM
- **Effort:** - (nothing to do)
- **Evidence, PostHog:** EXP/ExperimentView/ExperimentView.tsx:170
- **Evidence, ours:** experiments/findings.tsx
- **Status:** NEW


## Surveys

### 71. Launch asks nothing

- **In PostHog:** A dialog lists who will see it and when, then "Launch".
- **Here:** One click and real visitors see it.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** HIGH
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/wizard/SurveyWizard.tsx:265-310; SU/components/SurveysTable.tsx:158-186
- **Evidence, ours:** surveys/survey-actions.tsx:48-55
- **Status:** NEW

### 72. Resume asks nothing

- **In PostHog:** A dialog asks first.
- **Here:** One click.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/surveyDialogs.tsx:76-110
- **Evidence, ours:** surveys/survey-actions.tsx:57-62
- **Status:** NEW

### 73. Archiving a running survey

- **In PostHog:** It asks "Stop and archive" and stops the survey. A restored one stays stopped.
- **Here:** It archives at once. No end date is set, so "Restore" puts it live again at once, without a word.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/surveyDialogs.tsx:43-75
- **Evidence, ours:** surveys/survey-actions.tsx:98-102; crates/surveys/src/record.rs:142
- **Status:** NEW

### 74. From idea to live survey

- **In PostHog:** A guide: template, questions, where, when, look, then "Launch survey". A full editor is one click away, and the choice is remembered.
- **Here:** Template, one long editor, "Save as draft", then the page, then "Launch". There is no save and launch in one step.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** SU/wizard/SurveyWizard.tsx:265,421,479; SU/surveysLogic.tsx:687-697
- **Evidence, ours:** surveys/editor-page.tsx:22-110
- **Status:** NEW

### 75. Templates

- **In PostHog:** About 16: also open feedback, announcement, effort score, feature request, onboarding, beta feedback, errors.
- **Here:** 5: blank, NPS, satisfaction, product fit, interview.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/constants.tsx:300-730
- **Evidence, ours:** surveys/model.ts:407-441
- **Status:** NEW

### 76. List: launch, stop and resume in the row

- **In PostHog:** In the menu of the row.
- **Here:** Open the survey first.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/components/SurveysTable.tsx:158-258
- **Evidence, ours:** surveys/survey-actions.tsx:112-131
- **Status:** NEW

### 77. List: filters

- **In PostHog:** Type, status and creator.
- **Here:** Only search.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/components/SurveysTable.tsx:384-405
- **Evidence, ours:** surveys/surveys-page.tsx:51
- **Status:** NEW

### 78. Filter the results

- **In PostHog:** Filter by properties and by answers. A click on a bar shows these answers. "Count each person once". The choice is remembered.
- **Here:** Only a time range.
- **Kind:** MISSING
- **A daily user notices:** HIGH
- **Effort:** L, frontend and backend
- **Evidence, PostHog:** SU/SurveyViewRedesign/SurveyFilters.tsx:155-237; SU/components/question-visualizations/MultipleChoiceQuestionViz.tsx:240; SU/surveyLogic.tsx:2477-2531
- **Evidence, ours:** surveys/survey-page.tsx:101; surveys/results.tsx:53
- **Status:** NEW

### 79. From an answer to its person and recording

- **In PostHog:** The person is a link, and the answer has "View recording".
- **Here:** The distinct ID is plain text. Copy it and search under people. No recording.
- **Kind:** MISSING
- **A daily user notices:** HIGH
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/components/question-visualizations/VirtualizedResponseList.tsx:52-91
- **Evidence, ours:** surveys/results.tsx:214
- **Status:** NEW

### 80. Read all open answers

- **In PostHog:** A long list in the results, and rows that open.
- **Here:** The latest 5 in the results, with no link to the rest. The other tab shows at most 500.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/components/question-visualizations/VirtualizedResponseList.tsx
- **Evidence, ours:** surveys/results.tsx:158-169,263
- **Status:** NEW

### 81. Message for each new answer

- **In PostHog:** Tab "Notifications" on the survey sends answers to Slack and others.
- **Here:** None in surveys. Make a destination by hand and filter by the id of the survey.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** SU/components/SurveyNotifications.tsx; SU/Surveys.tsx:124
- **Evidence, ours:** surveys/survey-page.tsx:101-103; destinations/filters.tsx:19-21
- **Status:** NEW

### 82. History

- **In PostHog:** On the survey and on the list.
- **Here:** None. The API routes exist.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/Surveys.tsx:125
- **Evidence, ours:** crates/surveys/src/api.rs (listed route surveys/{id}/activity)
- **Status:** NEW

### 83. Settings: surveys off, default look

- **In PostHog:** A settings tab switches surveys on or off and sets the look of new ones.
- **Here:** A banner to turn surveys on. No way found to turn them off, and no default look.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend and backend
- **Evidence, PostHog:** SU/Surveys.tsx:126
- **Evidence, ours:** surveys/surveys-page.tsx:20-48; settings/ (searched, none)
- **Status:** NEW

### 84. Editor: when it goes away or stays away

- **In PostHog:** Hide after some seconds, cancel on an event, and filter the triggering event by property.
- **Here:** None of these.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** SU/SurveyEdit.tsx:1288; SU/SurveyEventTrigger.tsx:257-273
- **Evidence, ours:** surveys/targeting-editor.tsx:115-180
- **Status:** NEW

### 85. Editor: intro, Back and Skip, sending on click

- **In PostHog:** An intro screen, texts for Back and Skip, and going on as soon as an answer is chosen.
- **Here:** None of these.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** SU/SurveyEdit.tsx:1317,1347; SU/SurveyEditQuestionRow.tsx:885
- **Evidence, ours:** surveys/question-editor.tsx:113-197
- **Status:** NEW

### 86. Editor: order, pasting, flow, look

- **In PostHog:** Drag questions, paste a list of choices, see the flow of branches, ready colour themes.
- **Here:** Up and down buttons, one choice at a time, no picture of the flow, single colours.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** SU/SurveyEdit.tsx:1425
- **Evidence, ours:** surveys/question-editor.tsx:53-67,203-269,286-321
- **Status:** NEW

### 87. Variant of the linked flag

- **In PostHog:** Choose flag and variant together.
- **Here:** The variant can be chosen only after the survey was saved with the flag.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** SU/SurveyEdit.tsx
- **Evidence, ours:** surveys/targeting-editor.tsx:184-216
- **Status:** NEW

### 88. Translations

- **In PostHog:** Behind a feature flag.
- **Here:** For everybody.
- **Kind:** BETTER HERE
- **A daily user notices:** LOW
- **Effort:** - (nothing to do)
- **Evidence, PostHog:** SU/SurveyEdit.tsx:321
- **Evidence, ours:** surveys/editor-parts.tsx
- **Status:** NEW

### 89. Summary of answers by AI

- **In PostHog:** A summary above open answers.
- **Here:** None.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** L, frontend and backend
- **Evidence, PostHog:** SU/surveyLogic.tsx:2897
- **Evidence, ours:** -
- **Status:** KNOWN


## Error tracking

### 90. Status, severity and assignee in the row

- **In PostHog:** Three small menus in each row change the issue at once.
- **Here:** Tick the row and use the bar (no severity there), or open the issue. The assignee in the row is only text.
- **Kind:** MISSING
- **A daily user notices:** HIGH
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/components/TableColumns.tsx:120-190
- **Evidence, ours:** errors/issues-page.tsx:103-175,330-360 (about)
- **Status:** NEW

### 91. Select all, and a range with Shift

- **In PostHog:** A box in the header takes all, Shift takes a range.
- **Here:** One box after the other.
- **Kind:** MISSING
- **A daily user notices:** HIGH
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/components/TableColumns.tsx:53-100; ER/logics/bulkSelectLogic.ts
- **Evidence, ours:** errors/issues-page.tsx:103-111
- **Status:** NEW

### 92. The list remembers how you left it

- **In PostHog:** Status, order, assignee and severity are stored in the browser and return on the next visit.
- **Here:** Every visit from the menu starts with active, last seen, everybody.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/components/IssueQueryOptions/issueQueryOptionsLogic.ts:241-275
- **Evidence, ours:** errors/routes.tsx:42-55; errors/issues-page.tsx:73-75
- **Status:** NEW

### 93. What happened before the error

- **In PostHog:** Tab "Timeline": pages, console logs, steps and other events around the exception.
- **Here:** None. Open the recording, or search the events of the person.
- **Kind:** MISSING
- **A daily user notices:** HIGH
- **Effort:** M, frontend only
- **Evidence, PostHog:** ER/components/ExceptionCard/ExceptionCard.tsx:177; ER/components/ExceptionCard/Tabs/SessionTab/
- **Evidence, ours:** errors/issue-page.tsx:416-462
- **Status:** NEW

### 94. Recording beside the stack

- **In PostHog:** Tab "Recording" plays in the issue.
- **Here:** "Watch" leaves the issue for the replay page, at the right time.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** ER/components/ExceptionCard/ExceptionCard.tsx:184
- **Evidence, ours:** errors/issue-page.tsx:394-409
- **Status:** NEW

### 95. All recordings of an issue

- **In PostHog:** "View recordings", and a filter for exceptions with a recording.
- **Here:** Only single links in the rows.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** ER/scenes/ErrorTrackingIssueScene/ErrorTrackingIssueScene.tsx:109,232; ER/scenes/ErrorTrackingIssueScene/IssueEventsToolbar.tsx:20-28
- **Evidence, ours:** errors/issue-page.tsx:328-332
- **Status:** NEW

### 96. Link to one exception

- **In PostHog:** The address holds the exception, so a link opens the same one.
- **Here:** The choice is lost on reload, and a link opens the latest. Only the time in the row chooses, not the row.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/components/TableColumns.tsx:97-108; ER/scenes/ErrorTrackingIssueScene/errorTrackingIssueSceneLogic.ts:812
- **Evidence, ours:** errors/issue-page.tsx:300-317
- **Status:** NEW

### 97. Properties of an exception

- **In PostHog:** A table with a search field, and a switch for JSON.
- **Here:** Only one block of JSON.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/components/ExceptionCard/Tabs/PropertiesTab.tsx:25-55
- **Evidence, ours:** errors/issue-page.tsx:452-456
- **Status:** NEW

### 98. Click a share to filter

- **In PostHog:** A click on a browser, system or release filters the issue, with "Undo filter". All values open in a window, also for your own properties.
- **Here:** Six fixed shares with 5 values, not clickable. Type the filter by hand.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/components/Breakdowns/BreakdownDetailsDialog.tsx:39-140; ER/components/IssueFilterPreview/IssueFilterPreviewHeader.tsx:27
- **Evidence, ours:** errors/issue-page.tsx:465-540
- **Status:** NEW

### 99. Click the volume chart to zoom in

- **In PostHog:** Click a bar or drag over the chart to set the time, and go back.
- **Here:** The bars only show numbers.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** ER/components/IssueFilterPreview/TimeFilterPreview.tsx:63
- **Evidence, ours:** errors/issue-page.tsx:497-540
- **Status:** NEW

### 100. The person of an exception

- **In PostHog:** The person opens a card with details.
- **Here:** The name is plain text. The people page is not one click away.
- **Kind:** MISSING
- **A daily user notices:** HIGH
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/components/EventsTable/EventsTable.tsx:186-192,269-278
- **Evidence, ours:** errors/issue-page.tsx:323,427; persons/person-name.tsx:51-61
- **Status:** NEW

### 101. Insights tab

- **In PostHog:** Charts for exceptions, affected users, crash-free sessions and releases.
- **Here:** None. Build insights by hand.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend only
- **Evidence, PostHog:** ER/scenes/ErrorTrackingScene/ErrorTrackingScene.tsx:92; ER/scenes/ErrorTrackingScene/tabs/insights/
- **Evidence, ours:** errors/nav.ts; errors/issues-page.tsx:172-290
- **Status:** NEW

### 102. Alerts inside error tracking

- **In PostHog:** Configuration, Alerting: "New notification", choose "created", "reopened" or "spiking", choose where. The list shows existing alerts.
- **Here:** Nothing in error tracking leads there. Go to Destinations, make one, and find "New error", "An error is back" or "Many more errors than usual".
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** HIGH
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/scenes/ErrorTrackingConfigurationScene/alerting/ErrorTrackingAlerting.tsx:26-130
- **Evidence, ours:** destinations/filters.tsx:19-21; errors/ (searched, no link)
- **Status:** NEW

### 103. One place for configuration

- **In PostHog:** One tab for alerts, rules, spikes, source maps, releases and capture.
- **Here:** "Rules" and "Source maps" are pages beside the list. Capture is under Settings, Autocapture.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** frontend/src/scenes/settings/SettingsMap.tsx:958-1100
- **Evidence, ours:** errors/rules-page.tsx:67-90; settings/capture-pages.tsx
- **Status:** NEW

### 104. Rules: try before saving

- **In PostHog:** "Test" counts the exceptions that match.
- **Here:** No test. A suppression rule can drop too much, and what it drops is gone.
- **Kind:** MISSING
- **A daily user notices:** MEDIUM
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** ER/scenes/ErrorTrackingConfigurationScene/rules/RuleModal.tsx:156-167
- **Evidence, ours:** errors/rules-page.tsx:275-316
- **Status:** NEW

### 105. Rules: delete several, drag to order

- **In PostHog:** Selection mode and reorder mode.
- **Here:** One at a time, with up and down buttons.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/scenes/ErrorTrackingConfigurationScene/rules/RuleList.tsx:75-182
- **Evidence, ours:** errors/rules-page.tsx:117,160-180
- **Status:** NEW

### 106. Spikes: the last ones

- **In PostHog:** The settings list recent spikes and lead to alerts.
- **Here:** Only the numbers to set.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** ER/scenes/ErrorTrackingConfigurationScene/spike_detection/SpikeDetectionSettings.tsx:63,138
- **Evidence, ours:** errors/rules-page.tsx:330-391
- **Status:** NEW

### 107. Source maps

- **In PostHog:** Filter by valid or not, order, download, delete several.
- **Here:** Search and delete one.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend; bulk needs the backend
- **Evidence, PostHog:** ER/scenes/ErrorTrackingConfigurationScene/symbol_sets/SymbolSets.tsx:28-45,83-104,257-271
- **Evidence, ours:** errors/symbols-page.tsx:32-111
- **Status:** NEW

### 108. Releases

- **In PostHog:** A list with commit, branch and repository.
- **Here:** No page. The API has them.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/scenes/ErrorTrackingConfigurationScene/releases/Releases.tsx:49-120
- **Evidence, ours:** crates/errors/src/api/ (route error_tracking/releases)
- **Status:** NEW

### 109. Bulk: open all, hide from search

- **In PostHog:** Two more actions for ticked issues.
- **Here:** None.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/components/IssueActions/IssueActions.tsx:117,180
- **Evidence, ours:** errors/issues-page.tsx:295-375
- **Status:** NEW

### 110. Suppress similar issues

- **In PostHog:** A dialog offers to suppress others with the same message.
- **Here:** None. Write a rule by hand.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** ER/components/SuppressSimilarIssues/SuppressSimilarIssuesDialog.tsx; ER/scenes/ErrorTrackingIssueScene/ErrorTrackingIssueScene.tsx:357
- **Evidence, ours:** errors/issue-page.tsx:98-140
- **Status:** NEW

### 111. Filters joined by "or"

- **In PostHog:** A group of filters can be "all" or "any".
- **Here:** Always "all".
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend and backend
- **Evidence, PostHog:** ER/components/IssueFilters/issueFiltersLogic.ts
- **Evidence, ours:** errors/scope-bar.tsx; errors/routes.tsx:34-39
- **Status:** NEW

### 112. No exceptions in this time

- **In PostHog:** Buttons for a longer time and for clearing the filters.
- **Here:** A text that tells you to pick a longer time. It says the same if a filter is the reason.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/scenes/ErrorTrackingIssueScene/IssueEventsEmptyState.tsx:22-51
- **Evidence, ours:** errors/issue-page.tsx:341-344
- **Status:** NEW

### 113. Rename an issue

- **In PostHog:** Click the title and type.
- **Here:** Menu, Rename, dialog, Save.
- **Kind:** DIFFERENT FLOW
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/scenes/ErrorTrackingIssueScene/ErrorTrackingIssueScene.tsx
- **Evidence, ours:** errors/issue-page.tsx:123-126,222-250
- **Status:** NEW

### 114. Copy for a coding agent

- **In PostHog:** A button copies a prompt with the error.
- **Here:** "Copy stack trace" only.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** S, frontend only
- **Evidence, PostHog:** ER/ (AgentPromptButton)
- **Evidence, ours:** errors/issue-page.tsx:431
- **Status:** NEW

### 115. Split and tags

- **In PostHog:** Both behind feature flags.
- **Here:** For everybody.
- **Kind:** BETTER HERE
- **A daily user notices:** LOW
- **Effort:** - (nothing to do)
- **Evidence, PostHog:** ER/scenes/ErrorTrackingIssueScene/ErrorTrackingIssueScene.tsx:98-100
- **Evidence, ours:** errors/issue-page.tsx:126-131,152-215
- **Status:** NEW

### 116. Quick filters on the list

- **In PostHog:** A row of quick filters.
- **Here:** None. They are only on dashboards.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** M, frontend only
- **Evidence, PostHog:** ER/components/IssueFilters/
- **Evidence, ours:** errors/scope-bar.tsx
- **Status:** KNOWN

### 117. Tickets elsewhere, AI summary, comments

- **In PostHog:** Links to Linear, GitHub and others, a summary and a discussion.
- **Here:** None.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** L, frontend and backend
- **Evidence, PostHog:** ER/scenes/ErrorTrackingIssueScene/ScenePanel/; ER/scenes/ErrorTrackingIssueScene/IssueSummary.tsx
- **Evidence, ours:** errors/issue-page.tsx
- **Status:** KNOWN

### 118. Assign to a role

- **In PostHog:** People and roles.
- **Here:** People only.
- **Kind:** MISSING
- **A daily user notices:** LOW
- **Effort:** L, frontend and backend
- **Evidence, PostHog:** ER/components/Assignee/AssigneeSelect
- **Evidence, ours:** errors/parts.tsx
- **Status:** KNOWN


## Flows that are the same

- **Flags:** choices of the state filter, stale flags, search and filters in the address, a question when leaving a changed form, restoring deleted flags, encrypted payloads, persistence and device bucketing. A new flag starts on, at 0 %, with control and test at 50/50. Pausing and resuming a schedule. Confirming the on/off switch.
- **Early access:** the stages, linking an existing flag or making a new one, a question before deleting.
- **Experiments:** draft, launch, pause, resume, freeze, end, ship, reset, archive, delete and duplicate all exist. Archived ones have their own tab. Holdouts, shared metrics, CUPED, sequential testing, results by day.
- **Surveys:** question types, branching, conditions by address, device, element, event and flag, waiting time, repeating, a live preview, leaving single answers out of the results, a question before stopping, export as CSV.
- **Error tracking:** the list starts with active issues, last seen first, 7 days. Filters are in the address. An opened issue takes over time and filters. Bulk resolve, suppress, reopen and assign. Merge asks first. Library frames are hidden, with a switch. Grouping, assignment, severity, tag and suppression rules, spike settings.

## Left out on purpose

These exist in PostHog only behind feature flags, so they are not counted as missing: evaluation contexts, cohort from a flag, code search for a flag, flag notifications, request usage, the new rules editor, dragging conditions, deleting in other projects, hosted survey editor, adaptive limits, "match my site", logs and trace tabs in errors, rate limits, auto-resolve, "resolve in next release" and the Sentry move. I do not know which of them PostHog has switched on for its cloud users.

## Not settled

- **Suppress similar issues:** the dialog sits on the issue page without a feature flag there. I did not check whether what opens it has one.
- **Recordings of a variant, insights tab, timeline:** marked "frontend only" or M because the data is in events. I did not check that our query API gives them fast enough.
- **Deleting a flag used by a running experiment or survey:** our server code for flags has checks for early access and for flags that depend on it. I found none for experiments and surveys there, and did not look for a check elsewhere.
- **Editing a planned flag change, and a new end date for experiments:** I did not follow the server rules to the end.
- **NPS over time in survey results:** not compared.
- **Stack trace:** I did not find where PostHog stores the switch for library frames, so I cannot say if it is remembered. Ours is not (errors/stack.tsx:43).
- **Read by labels, not line by line:** the PostHog survey editor, experiment metric forms and shared metric pages. Small options in them can be missing from this list.
- **Not opened:** anything below `ee/`. PostHog's mobile layouts, toolbar and Max AI flows were not compared.
