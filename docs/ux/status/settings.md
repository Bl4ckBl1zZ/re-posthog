# Lane `settings`: settings, account, sign-in, instance, comments and history

The lane is merged, and v0.2.0 was compiled and tested as a whole. What each run showed is in the report of the round; what is not fully done stands in [LEFT.md](../LEFT.md), and differences that stay in [differences.md](../../differences.md).

## Entries of `1-shell.md`

| Entry | State | What |
|---|---|---|
| 14 notifications | done | Mails to those who are mentioned (on) and when somebody joins (off until somebody chooses the organisation), with switches on the page of notifications |
| 19 settings one by one | done | Asked for by `shell`. A search above the menu of the settings finds each setting. The command palette of `shell` reads the same list |
| 23 passkeys, Google, GitHub, SSO | not | Waits for the owner |
| 24 an ended session keeps the page | done | Better here, kept |
| 25 strength of a password | done | A bar and a hint while typing: new account, invite, reset, change |
| 26 first steps | done | `/onboarding` on the whole screen: products, SDK, their settings, invites, what is left. Then "Quick start" in the sidebar, for those who began the first steps |
| 27 new project in a dialog | done | `NewProjectDialog`, from the account menu and the list of projects |
| 28 settings are saved at once | done | Switches and choices at once, with the old value back after a fault. Typed text has a button, as in PostHog |
| 29 new time zone | done | Asks first, unless the offset is the same. Also for the first day of the week |
| 30 settings of products | partly | A page for each product. New: chart colours, base currency, channel types, defaults of experiments (method, confidence, conversion window), flag persistence, required tags and the question before a change of flags, surveys, the test user filter for all insights. **Not there**: data attributes, extra bots, bounce rate, person "last seen", time of recalculation and smallest effect of experiments, usual look of surveys. Our server does not use such a value yet, and a switch without effect is a dead button |
| 31 small settings | done | Pictures and logos, tags, moving a project, organisation ID, notice for members, mail when somebody joins. The menu shows the logos and groups projects by tag |
| 32 many invites at once | done | Up to 20, each with a name, level and projects, and one message |
| 33 the link of an invite | done | Stays in the table until it is used. One that went out by mail is never shown, since it proves the address. "Send again" makes a new link |
| 34 list of members | done | Search, projects, second factor, last login, CSV, and what goes on when somebody leaves |
| 35 change and renew keys | partly | Edit and roll for both kinds, expiry and description for personal ones. Keys of a project have no expiry, and no columns "Created by" and "Last rolled": the server does not store these |
| 36 a new key has no access | done | Until somebody chooses scopes or a preset |
| 37 replace the token | done | Type RESET |
| 38 sign out a browser | done | Asks first. With place and kind of the sign-in |
| 39 activity log | partly | Sentences with old and new values, diff, links to an entry, all filters in the address, CSV, open to all who can open the project. **Not there**: Excel, and sending entries to a destination |
| 40 comments | done | Threads, tasks, mentions with mail, reactions, edit, delete with "Undo", links to a comment. Comments of PostHog were not copied, and it is deleted |
| 44 sharing dialog | done | By `dashboards` |
| 45 passwords of shared pages | done | Better here, kept |
| 46 who may open a private project | done | Page "Access control" with the `ProjectAccessPanel` of `shell`, and "Manage project access" in the list of members |

Of the entries that `BUILD.md` gives to this lane (23 to 40, 44, 45; 20 in all): 16 done, 3 partly (30, 35, 39), 1 not (23, which waits for the owner).

## Entry 76 of `6-logs-ai-rest.md`: rules that drop events

Done, at `data-management/event-filtering` as in PostHog. Groups in each other, AND, OR, NOT, dragging, test cases, "Show as text". A filter does not go
live while a test case fails, and before it does a dialog says how many events of the last 24 hours it would have dropped, by name.
The dry run differs: PostHog counts from then on, we count the events of the last day again after each change. Nothing is dropped in both.

## Pages compared with PostHog

Read against the code of PostHog in the classic shell.

- **Settings, all sections**: same menu, order, titles and anchors. Not there, as the products do not exist here: billing, roles, proxies, approvals,
  integrations, MCP, support, data warehouse, AI consent. "Environments" is ours. "Logs" and "Session replay" open the pages of their lanes.
- **Members, API keys, activity logs, profile, danger zones**: same columns, menus, questions and empty texts, but for what the table above says.
- **Event ingestion filtering**: one row of two numbers ("Dropped", "Would be dropped") instead of a chart by hour.
- **Instance**: now "System status" with the tabs "System overview" and "Internal metrics" of PostHog, and one for deleted projects. Our overview has panels and not
  one table. Not there: "Settings" (ours are in the environment of the server) and "Staff users" (nobody can be made an administrator of the installation in the app).
- **Sign-in**: address and password stay on one page (entry 22 is not of this lane).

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
