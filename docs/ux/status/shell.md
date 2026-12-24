# Lane `shell`: frame, sidebar, search, folders, notifications

Branch `ux/shell`. **Nothing here was compiled, type-checked, linted or tested.** It was written and read only. The first run of the
compiler and of the tests is that of the round.

## Entries

| Entry | State | What |
|---|---|---|
| 1, change of project keeps the page | done | Menu, `g p` and the palette. Settings and lists stay, one thing leads to its list; between environments of a project insights, dashboards, cohorts and actions stay open |
| 2, starred | done | Star on each page of the sidebar, on files, and `StarButton` for the pages of things. Own order by dragging, or Alt and the arrow keys. Kept by the server for each person |
| 3, recent | done | "Recents" in Files (15, closed at first), 5 in the empty palette. Only pages that call `useRecent` are noted, see below |
| 4, folders | done | Tab "Files": tree, search, kind, only mine, order, new, rename in place, drag and drop, several at once, shortcuts, right click, Undo. `FolderOf` and `MoveToFolder` for the pages |
| 5, own sidebar | done | "Customise sidebar" at Home: home page, starred pages, star pages when they are first used. "All products" can be closed |
| 6, close and widen | done | Ctrl+B, `[`, dragging the edge, arrows on it, double click. Closed it shows pictures and opens over the page for once |
| 7, own home page | partly | Home, a search page, or a dashboard (the own one of `dashboards`, or that of the project). The start page itself belongs to `dashboards`; the box to ask the assistant is a product of its own |
| 8, keys | done | `mod+k`, `mod+b`, `[`, `]`, `?`, `g p`, `g o`, `g a`, `g t`, `g h`, `g s`, `s q l`. Those of single pages belong to their lanes. Clashes: see below |
| 9, panel of a page | done | Place, width, memory, `]`, `#panel` in the address. What is in it comes from the pages |
| 10, names in place | not here | `SceneHeader` of `parts` does it, and each lane uses it |
| 11, menus in the sidebar | done | Dashboards: new, pinned. Replay: collections. Insights: new by type. Folders: "New…". All: open in new tab, copy link |
| 12, one menu | done | Project, organisation and account at the top left |
| 13, invites to you | done | Dot at the menu; join or decline there |
| 14, notifications | partly | Mails for errors assigned to you, failing destinations with a threshold, three weekly summaries, projects that send nothing, reminders: all off until a person switches them on. Switches for the two mails of `settings`, mentions and new members, which are **on** from the start. Not: exposed keys (nothing here looks for them) |
| 15, help | partly | SDK setup, keys, warnings, live events, instance, version. PostHog's documentation, status and changelog are its own; there is no page of exports |
| 26, first steps | done | The page is that of `settings`. Here: the whole screen, with only the menu of project and account; new projects, environments and organisations start there, and so does a project without events until the steps are done or skipped. Plain members, who cannot take them, see the SDK setup. "Quick start" is in the sidebar above the settings |
| 27, new project | done | Dialog of `settings`, from the menu and the list of projects. `/new-project` stays for people without a project |
| 31, small settings | done | In the frame: logos of projects and of the organisation, projects grouped by tag, the notice for members above each page. "Invite members" opens the dialog |
| 16, persons and groups | done | By name, address or id |
| 17, filters | done | `is:`, `createdBy:`, `in:`, `name:`, `-`, quotes, suggestions, "See all", "View all" |
| 18, new tab | done | Ctrl+Enter, Ctrl+click, middle button; also for projects |
| 19, single settings | done | The palette finds them by title and scrolls to them. The list is that of `settings` (`sections.ts`), which also has the box above its menu |
| 20, "Log out" and "New …" | done | Some need the page to open its dialog, see below |
| 21, 22 | - | "Better here", nothing to do. Projects are still in the palette |
| 43, Undo after deleting | partly | `toast.undo` of `parts` is all that a page needs. The lanes of the pages use it. Surveys stay in the database now (`errors`), and are left out here in search, recents, stars and folders. Early access features are really deleted by the server |
| 46, private projects | done | "Who has access" in the menu: open to all or only to chosen people, with roles. `ProjectAccessPanel` is the same for the page of the settings |

Of 27 entries 20 are done, 4 partly (7, 14, 15, 43), and 3 needed nothing here (10, 21, 22). 26, 27 and 31 are for their part in the frame.

Added on request: `ShortcutHelp` is mounted, `setProjectCalendar` is called, no second button for the panel on large screens, `GET tags/`,
and "SQL variables" in the sidebar below the definitions (PostHog has it in its group "Schema").

Added at last, collected from all lanes: `s q l`; recent events and properties open their own pages; the kind `batch_export` in palette, search, recents and
stars; pictures for `group`, `session` and `session_recording`; "Collections" instead of "Playlists", also as the folder `Unfiled/Collections` (`is:playlist` still
works); early access features open their own pages; an old address keeps its search when it leads to a new one (`withOldSearch`); deleted surveys are nowhere;
`reopen` before the palette and the keys go to a list.

From `settings`: an invite that is accepted in the app gives the projects that come with it, tells the other members, and has the name in the log, as the link
in the mail does. What stands behind `#` in an old address is kept.

**Quick start is not shown in projects that were there before.** The button of `settings` alone would show in every project ("Create your first insight"), so everybody
would see it after the update. The sidebar shows it only when somebody has chosen products or has done or skipped the first steps (`QuickStart` in `app/sidebar.tsx`).

## To decide

- **Mails about new members are on for everybody**, by the server of `settings` (`mail_new_member` in `login.rs`; PostHog does the same). They did not exist before, so
  people notice them after the update, although the owner wants no such mails without a choice. To turn that round: the SQL there, and the default in
  `readNotifications` here. Mentions need somebody to write a comment, which is new as well.
- PostHog opens the quick start with `g s`. Here `g s` leads to the settings.

## Keys that clash

All `ux/*` branches were searched for keys that begin `g …` or `s …`, in `useShortcut` and in listeners of their own.

- **`replay`, a recording (`recording-view.tsx`): `s` takes a picture and `t` opens the list of recordings.** The player listens first and takes them. While one is open,
  `s q l` saves a picture and does not go to SQL, and `g t` opens the list and leaves the theme alone. PostHog's player has `s` too, so nothing was changed. If it
  disturbs, `useKeys` in `player/keys.ts` would have to leave out a key that goes on with a sequence.
- No other page has a single `g` or `s`. `p`, `h` and `l` (`logs`, `ai`) are only later keys of a sequence, and the sequence wins there.

## Compared with PostHog's layout

| Part | The same | Still different |
|---|---|---|
| Sidebar | Menu and search on top, tabs, Home, Starred, products, footer; 215 px at first, closed 45 px | No tab "Chat". Our groups of products and their names. Rows are 30 px high |
| Files | Starred, Recents, Files, in this order; menu "…" beside the search | A search or filter shows a flat list with the folder behind each name, not a tree. No "Delete" for the things themselves: that is on their pages |
| Folders | Own ones first, `Unfiled` with one folder for each kind last | Deleting a folder moves what is in it to the folder around it. PostHog deletes it. Ours is safer, on purpose |
| Menu at the top left | Order, submenus, search for many | - |
| Palette | Groups, footer with keys | "Recents" hold what was opened, not what was searched |
| Panel of a page | At the right, 330 px, edge to drag | - |

## Wanted from others

**All lanes with a page for one thing**: call `useRecent(type, ref, name)`, put `StarButton` into the actions of `SceneHeader`, and `FolderOf` and
"Move to…" (`MoveToFolder`) into the `ScenePanel`. The types are in `app/kinds.ts`. Without it, recents stay empty. At the last look all lanes with such pages did, but experiments have none, and events and properties have no star.

**A new thing by `?new=true`**: `dashboards` (also annotations), `replay` and `sql` open it now. Nothing is left to do.

**Lists that take the search as `?search=`** ("View all …"): `dashboard`, `insights`, `feature_flags`, `cohorts`, `actions`, `replay/playlists`, `experiments`, `surveys`,
`early_access_features`, `destinations`, `error_tracking`, `ai/prompts`. Those that have it by another name: change `list` in `app/kinds.ts`, or take both.

**settings**
- The palette takes all settings from `ALL_SETTINGS` of `sections.ts`, and `section.to` with the id as the address. A new or renamed setting needs no change here. Please keep that export.
- `Notifications` is a page of `features/shell`, in your menu and your layout already.
- `mock.ts`, `PATCH /api/projects/:project/`: it set the name to nothing when only `is_private` was sent. Please look once more.
- `auth/api.ts`, `NotificationSettings`: `issue_assigned` is off without a choice, and `pipeline_failed` is `none`, `own` or `all`. The comments and the type there still say what it was before.
- Tests in `app/` that go through your pages were changed to fit your branch as of `505f81dd`: `app`, `requests`, `session`, `switching`, `palette`, and `e2e/frame.spec.ts`. If you change
  labels of keys, the profile or the web addresses after that, look there.

**dashboards**
- "Set as your homepage" in the menus of dashboards: `useHomeChoice()` of `app/home-choice.ts` keeps it by your `home/` and makes "Home" open it (entry 7).
- `features/dashboards/search.ts` and `searchQuery` have no user any more.

**Undo (43)**: `flags` for early access features: the server needs a `deleted_at`. Then `search.rs` has to leave them out too, as it does with surveys.

**sql**: the command "SQL variables" in `nav.ts` can go. It is in the sidebar, and the palette leaves the second one out.

**parts**: `components/search-list.tsx` has no user any more.

**web/README.md**: its line about `app/` names the switcher; it is a menu now (`app/account-menu.tsx`).

## Changes of the API

All below `/api/projects/{id}/` unless written out:

- `GET, POST, PATCH starred/`, `DELETE starred/{id}/`; `GET, POST recent/`
- `GET, POST, PATCH folders/`, `POST folders/delete/`, `GET folders/entries/`, `GET folders/of/`, `POST folders/move/`, `POST folders/shortcuts/`, `DELETE folders/shortcuts/{id}/`
- `GET, POST reminders/`, `PATCH, DELETE reminders/{id}/`
- `GET tags/`: a list of texts, at most 5000
- `GET search/`: new `not_q`, `not_entities`, `created_by`, `not_created_by`, `folder`, `not_folder`, `name`, `not_name`, `limit`; the kinds `destination` and `batch_export`; every word has to be found, in any order
- `GET /api/users/@me/invites/`, `POST` and `DELETE /api/users/@me/invites/{invite}/`
- `users.settings` has the new keys `sidebar` and `notifications`. In `notifications`, `issue_assigned` is `true` or not, and `pipeline_failed` is `none`, `own` or `all`; missing means no mail
- Migrations 0053 and 0054. Jobs `notices.look` (every 5 minutes) and `notices.send`

## `docs/differences.md`

- Goes: "sidebar folders" in the row with managed proxies and billing.
- New: deleting a folder keeps what is in it. No mails for exposed keys. Mails about new members come unless they are switched off. The palette also changes the project.
- New: mails about assigned errors and failing destinations are off until somebody switches them on. PostHog sends them without asking. So nobody notices a change after the update.

## Likely to break in the round

**Compiler**
- `app/` imports `app-link`, `shortcut-help`, `lib/shortcuts`, `setProjectCalendar`, `toast.undo` and `MenuItems`/`MenuMore` from `ux/parts`; `reopen` too; `own_dashboard` and `project_dashboard` from
  `ux/dashboards`; `ALL_SETTINGS`, `Logo`, `MemberNoticeBar`, `QuickStartButton`, `NewProjectDialog`, `InviteDialog` and the route `onboarding` from `ux/settings`; and `features/shell/nav.ts` needs the route of `ux/sql`. Without these branches it does not compile.
- `app/scene-panel.tsx` is used by `components/scene.tsx`, which other files of `app/` load again. Only inside of functions.
- `SideLink` casts a text to `LinkProps`; the generics of Base UI in `search-box.tsx`; `exactOptionalPropertyTypes` in `side-row.tsx`.
- `accounts/invites.rs` needs `projects_of_invite`, `join_projects`, `tell_of_new_member` (`login.rs`) and `person_name` (`organizations.rs`) of `ux/settings`. `may_join` there has to stay `pub`.
- `search.rs` needs `surveys.deleted_at` of migration 0070 (`ux/errors`). Without it, search, recents, stars, folders and the weekly digest all fail.
- The SQL of `folders.rs`, `notices.rs`, `sidebar.rs`, `search.rs` and `tags.rs` has never run.

**Merging**: `lib.rs` of `app-product` (also `dashboards`), and `accounts/mod.rs`, `me.rs`, `login.rs`, `tests/accounts/main.rs` and `endpoints.rs` with its number of endpoints (also `settings`).

**Tests**
- All that count buttons or links: the sidebar has a star and a menu at each page.
- Those that look for a link "Persons" on the lists of persons, cohorts and groups find two: in the sidebar and in the tabs. "Activity" is one entry, and "Groups" only in the palette.
- `e2e/settings.spec.ts` and `e2e/back-button.spec.ts` were read and should still fit.

**Pictures:** every one with the frame is different and has to be taken anew.
