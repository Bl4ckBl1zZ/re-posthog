# Lane `settings`: settings, account, sign-in, instance, comments and history

Branch `ux/settings`. **Nothing here was compiled, type-checked, linted or tested.** It was written and read only: by one agent, without the
second reader that `AGENTS.md` asks for. The first run of the compiler and of the tests is that of the round.

## Entries of `1-shell.md`

| Entry | State | What |
|---|---|---|
| 14 notifications | partly | Asked for by `shell`. Mails to those who are mentioned, and when somebody joins, are sent. The page of notifications has no switches for the two yet, see "Wanted from others" |
| 19 settings one by one | done | Asked for by `shell`. A search above the menu of the settings finds each setting. The command palette of `shell` reads the same list |
| 23 passkeys, Google, GitHub, SSO | not | Waits for the owner |
| 24 an ended session keeps the page | done | Better here, kept |
| 25 strength of a password | done | A bar and a hint while typing: new account, invite, reset, change |
| 26 first steps | partly | `/onboarding`: products, SDK, their settings, invites, what is left. Then a list "Quick start". It is inside the frame and not on a full screen, and the frame does not show the button "Quick start" yet |
| 27 new project in a dialog | partly | `NewProjectDialog` is there. The account menu still opens the page `/new-project`, which has the same form |
| 28 settings are saved at once | done | Switches and choices at once, with the old value back after a fault. Typed text has a button, as in PostHog |
| 29 new time zone | done | Asks first, unless the offset is the same. Also for the first day of the week |
| 30 settings of products | partly | A page for each product. New: chart colours, base currency, channel types, defaults of experiments (method, confidence, conversion window), flag persistence, surveys, the test user filter for all insights. **Not there**: data attributes, extra bots, bounce rate, person "last seen", time of recalculation and smallest effect of experiments, required tags and the question before a change of flags, usual look of surveys. Our server or the pages of these products do not use such a value yet, and a switch without effect is a dead button |
| 31 small settings | partly | Pictures and logos, tags, moving a project, organisation ID, notice for members, mail when somebody joins. The notice, the logos and the grouping by tags are not in the frame yet |
| 32 many invites at once | done | Up to 20, each with a name, level and projects, and one message |
| 33 the link of an invite | done | Stays in the table until it is used. One that went out by mail is never shown, since it proves the address. "Send again" makes a new link |
| 34 list of members | done | Search, projects, second factor, last login, CSV, and what goes on when somebody leaves |
| 35 change and renew keys | partly | Edit and roll for both kinds, expiry and description for personal ones. Keys of a project have no expiry, and no columns "Created by" and "Last rolled": the server does not store these |
| 36 a new key has no access | done | Until somebody chooses scopes or a preset |
| 37 replace the token | done | Type RESET |
| 38 sign out a browser | done | Asks first. With place and kind of the sign-in |
| 39 activity log | partly | Sentences with old and new values, diff, links to an entry, all filters in the address, CSV, open to all who can open the project. **Not there**: Excel, and sending entries to a destination |
| 40 comments | done | Threads, tasks, mentions with mail, reactions, edit, delete with "Undo", links to a comment. Comments of PostHog were not copied, and it is deleted |
| 44 sharing dialog | not here | Done by `dashboards` (`features/dashboards`), but for the link that opens the insight as a template |
| 45 passwords of shared pages | done | Better here, kept |
| 46 who may open a private project | done | Page "Access control" with the `ProjectAccessPanel` of `shell`, and "Manage project access" in the list of members |

Of the entries that `BUILD.md` gives to this lane (23 to 40, 44, 45; 20 in all): 12 done, 6 partly, 2 not (23 waits for the owner, 44 belongs to `dashboards`).

## Entry 76 of `6-logs-ai-rest.md`: rules that drop events

Done, at `data-management/event-filtering` as in PostHog. Groups in each other, AND, OR, NOT, dragging, test cases, "Show as text". A filter does not go
live while a test case fails, and before it does a dialog says how many events of the last 24 hours it would have dropped, by name.
The dry run differs: PostHog counts from then on, we count the events of the last day again after each change. Nothing is dropped in both.

## Pages compared with PostHog

Read against the code of PostHog in the classic shell, never seen on a screen.

- **Settings, all sections**: same menu, order, titles and anchors. Not there, as the products do not exist here: billing, roles, proxies, approvals,
  integrations, MCP, support, data warehouse, AI consent. "Environments" is ours. "Logs" and "Session replay" open the pages of their lanes.
- **Members, API keys, activity logs, profile, danger zones**: same columns, menus, questions and empty texts, but for what the table above says.
- **Event ingestion filtering**: one row of two numbers ("Dropped", "Would be dropped") instead of a chart by hour.
- **Instance**: now "System status" with the tabs "System overview" and "Internal metrics" of PostHog, and one for deleted projects. Our overview has panels and not
  one table. Not there: "Settings" (ours are in the environment of the server) and "Staff users" (nobody can be made an administrator of the installation in the app).
- **Sign-in**: address and password stay on one page (entry 22 is not of this lane).

## Wanted from others

**mcp** (or who merges it). *Breaks the compiler and the menu of the settings*: `sections.ts` has another form now, and the merge does not notice. Put this in place of the entry with `group: 'You'`:

```ts
{
  level: 'You',
  label: 'Connected apps',
  to: at('connected-apps'),
  keywords: 'oauth mcp assistant claude cursor codex chatgpt revoke',
  settings: [{ id: 'connected-apps', title: 'Connected apps' }],
},
```

Its page should use `SettingsPage` and `<Setting id="connected-apps">` of `features/settings/setting.tsx`. The conflict in `routes.tsx`: keep both.

**shell**
- `accounts/invites.rs`, `accept`: before the invite is deleted `projects_of_invite`, after the membership `join_projects`, after the commit `tell_of_new_member` (all in `login.rs`),
  and `person_name` in the entry of the log. **Until then an invite that is accepted in the app gives none of its projects.**
- Notifications: switches for `mentions` (default on) and `member_joined_off` (list of organisations, default none), and keep keys of `notifications` that it does not know.
  Both mails say that they can be turned off there.
- Frame: `MemberNoticeBar` above each page when `organization.member_notice` is there, and `QuickStartButton`.
- Account menu: `NewProjectDialog` for "New project", `Logo` for pictures, and `tags` of the projects as groups.
- New environments and organisations, and the start page without events: to `/onboarding` until `settings.onboarding_done`, instead of `settings/install`.
- `app/redirects`: keep what stands behind `#`.
- `InviteDialog` is in `settings/invite-dialog.tsx`.
- The page is called "General" now and no longer "Install and token": help menu, `frame.spec.ts`. "New key" is "Create personal API key", its box "Label", and a scope must be chosen. "Sign-in and sessions" is in "Profile".

**dashboards**: the link of entry 44 that opens an insight as a template in another project.

**data**
- `stopStoring` in `definitions/api.ts` drops events for good at once. The question before it could show the number of `tryEventFilter` (`settings/api.ts`). Its text says "Settings → Filters takes it back": that is "Event ingestion filtering" now.
- `definitions/warnings.ts`: warnings of the filter should link to `data-management/event-filtering`, and that of cookieless events to `settings/web-analytics`. A link to the filter in data management.

**replay**: `item_time` of a comment instead of `[1:23]` in its text. `commentedItemsQuery(teamId, 'Replay', search)` for the filter by comments and the collection "commented".

**web**: `health.ts`, "Authorized URLs": `settings/web-analytics` instead of `settings/project` (with its test).

**flags**: `features/flags/experiments-tab.tsx` imports `@/features/experiments/remaining`, which is in no branch. Also the question before a change of a flag, and required tags, if they are wanted (entry 30).

**ai, dashboards, data, insights**: `ai/missing.ts`, `dashboards/filter-bar.tsx`, `cohorts/used-in.tsx` and `insights/test-accounts.tsx` link to `settings/filters`. That leads on, but `settings/project#internal-user-filtering` is the place.

**All who write to the activity log**: only entries made with `app_core::activity::changes` have old and new values. Accounts, projects, environments and keys do. Others show names of fields.

## Changes of the API

Below `/api/`. Typed by hand in `features/settings/api.ts`, `auth/api.ts` and `discussion/api.ts` with `request()`: `web/openapi.json` and `schema.d.ts` must be made again.

- `projects/{team}/comments/`: list, make, change, `count/`, `items/`, `{id}/complete/`, `reopen/`, `reactions/`
- `projects/{team}/event_filter/try`: how many events of the last day a filter fits. Scope `query:read`
- `organizations/{id}/invites/bulk/`, `invites/{id}/resend/`. An invite has `name`, `projects` and `invite_link`, and a new one takes `name`, `projects` and `message`
- `organizations/{id}/project_members/`, `members/{user}/belongings/`. Members have `last_login_at`, `is_email_verified`
- `projects/{id}/move/`, `environments/{id}/apply_test_account_filter/`
- `users|organizations|projects/{id}/picture/`: read, set, remove. `picture` in all three, `tags` in projects, `member_notice` in organisations
- `users/@me/change_email/cancel/`. Sessions have `address`, `place`, `method`
- `environments/{id}/project_secret_api_keys/{key}/` takes PATCH, and `roll/`. Personal keys have `description`
- `activity_log/`: more filters, `is_system`, and `export/` as CSV. **Changed**: `detail.changes` can have `{field, before, after}` instead of names, and an entry of a project has its name
- Migrations 0055 and 0056. New settings: `event_filter_draft`, `onboarding_products`, `onboarding_tasks`, `onboarding_done`

## `docs/differences.md`

- Goes: "New rules that drop events cannot be made in the app".
- "Recordings: no comments and no summaries by AI" (and point 3 at the top): only the summaries stay, if `replay` agrees.
- "Notebooks and comments": only notebooks. New: comments of PostHog were not copied.
- "The choice to leave out test users …": the switch is called "Enable this filter on all new insights" now, in Settings, Customization.
- New: the dry run of the event filter shows the last day and does not count on. Settings of entry 30 that are not there. Activity: no Excel, no destination.
- New: "Staff users" of the instance page.

## Likely to break in the round

1. `sections.ts` with `mcp`, see above.
2. **Before the merge** this branch does not compile alone: `disabledReason` is in `parts`; `@/app/project-access` and the route `settings/notifications` are in `shell`.
3. Conflicts, tried with all branches as of 24 December: `definitions/src/lib.rs` (`data`: keep both routes), `accounts/endpoints.rs` (`shell`: keep both lists, `ELSEWHERE` has **20**), `settings/routes.tsx` (`mcp`).
4. `crates/api/tests/routes.rs`: `READS` has 26 with the endpoint of the filter. Others that add one must count up.
5. Tests of others that know the old settings: `app/*.test.tsx`, `definitions.test.tsx`, `frame.spec.ts`, `web/e2e` pictures of the settings and of the instance page.
6. SQL that only a real database checks: `mail_new_member`, `belongings`, `moveProject` with its foreign keys, the list of comments, filters of the activity log.
7. Strict types: `RuleSwitch` (keys of `Organization`), `eventFilter` trees, `linkOptions` in `discussion/sentences.ts`, `sqlx(flatten)` and `serde(flatten)` with `default` in `CreateInvite`.
8. Compared with the old behaviour: the activity log of a project is open to all its members, as in PostHog. Values of settings that the server does not know are left out, only their name is there.
