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
| 8, keys | partly | `mod+k`, `mod+b`, `[`, `]`, `?`, `g p`, `g o`, `g a`, `g t`, `g h`, `g s`, `s q` (PostHog: `s q l`; `lib/shortcuts.ts` can do two keys). Those of single pages belong to their lanes |
| 9, panel of a page | done | Place, width, memory, `]`, `#panel` in the address. What is in it comes from the pages |
| 10, names in place | not here | `SceneHeader` of `parts` does it, and each lane uses it |
| 11, menus in the sidebar | done | Dashboards: new, pinned. Replay: playlists. Insights: new by type. Folders: "New…". All: open in new tab, copy link |
| 12, one menu | done | Project, organisation and account at the top left |
| 13, invites to you | done | Dot at the menu; join or decline there |
| 14, notifications | partly | Mails for errors assigned to you, failing destinations with a threshold, three weekly summaries, projects that send nothing, reminders. Not: mentions (comments are new in `settings`), and exposed keys (nothing here looks for them) |
| 15, help | partly | Install, keys, warnings, live events, instance, version. PostHog's documentation, status and changelog are its own; there is no page of exports |
| 16, persons and groups | done | By name, address or id |
| 17, filters | done | `is:`, `createdBy:`, `in:`, `name:`, `-`, quotes, suggestions, "See all", "View all" |
| 18, new tab | done | Ctrl+Enter, Ctrl+click, middle button; also for projects |
| 19, single settings | partly | The palette finds them by title and scrolls to them. The box above the menu of the settings belongs to `settings` |
| 20, "Log out" and "New …" | done | Some need the page to open its dialog, see below |
| 21, 22 | - | "Better here", nothing to do. Projects are still in the palette |
| 43, Undo after deleting | partly | `toast.undo` of `parts` is all that a page needs. Insights, dashboards, annotations, playlists, cohorts, actions, destinations have it in their lanes now. The server can also restore flags and experiments. Surveys and early access features are really deleted by the server; both belong to other lanes, so nothing was changed there |
| 46, private projects | done | "Who has access" in the menu: open to all or only to chosen people, with roles. `ProjectAccessPanel` is the same for the page of the settings |

Of 24 entries 15 are done, 6 partly (7, 8, 14, 15, 19, 43), and 3 needed nothing here (10, 21, 22).

Added on request: `ShortcutHelp` is mounted, `setProjectCalendar` is called, no second button for the panel on large screens, `GET tags/`,
and "SQL variables" in the sidebar below "Definitions" (PostHog has it in its group "Schema").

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
"Move to…" (`MoveToFolder`) into the `ScenePanel`. The types are in `app/kinds.ts`. Without it, recents stay empty. At the last look only `data`, `ai` and `errors` did.

**A new thing by `?new=true`**: open the dialog for a new one when the address has it, and take it out of the address. Until then the list opens without it.
- `dashboards`: `dashboard?new=true`, `annotations?new=true`
- `replay`: `replay/playlists?new=true`
- `flags`: `early_access_features?new=true`
- `sql`: `sql?new=true` opens an empty tab

**Lists that take the search as `?search=`** ("View all …"): `dashboard`, `insights`, `feature_flags`, `cohorts`, `actions`, `replay/playlists`, `experiments`, `surveys`,
`early_access_features`, `destinations`, `error_tracking`, `ai/prompts`. Those that have it by another name: change `list` in `app/kinds.ts`, or take both.

**settings**
- `sections.ts`: add `Notifications` (`/project/$teamId/settings/notifications`, group "You"). The route exists in `features/shell` and uses your layout.
- `project-page.tsx`: `<ProjectAccessPanel />` of `app/project-access.tsx`.
- A box above the menu that searches in `SETTINGS` of `app/settings-index.ts`. A setting that is renamed or added should be changed there too.
- `mock.ts`, `PATCH /api/projects/:project/`: it sets the name to nothing when only `is_private` is sent.
- `auth/mock.ts`, `PATCH /api/users/@me/`: keep `settings`, and give them back.
- Export `InviteDialog`, so that "Invite members" can open it at once. Now it leads to the page of the members.
- **These tests break by the new menu**: `own.test.tsx` (`pick`) and `saving.test.tsx` (lines 84 to 92) look for `option`. "New project" and "New environment" are now
  `menuitem` below the `menuitem` "Web shop" ("New environment" is below "Production" if there are several), and "New organisation" is below "Northwind". The button still has
  "Change project" in its name.

**dashboards**
- "Set as your homepage" in the menus of dashboards: `useHomeChoice()` of `app/home-choice.ts` keeps it by your `home/` and makes "Home" open it (entry 7).
- `features/dashboards/search.ts` and `searchQuery` have no user any more.

**Undo (43)**: `flags` for flags and experiments: PATCH `deleted: false` works already. `errors` for surveys and `flags` for early access features: the server needs a `deleted_at`.

**sql**: the command "SQL variables" in `nav.ts` can go. It is in the sidebar, and the palette leaves the second one out.

**parts**: `components/search-list.tsx` has no user any more. Three keys one after the other in `lib/shortcuts.ts`, for `s q l`.

**web/README.md**: its line about `app/` names the switcher; it is a menu now (`app/account-menu.tsx`).

## Changes of the API

All below `/api/projects/{id}/` unless written out:

- `GET, POST, PATCH starred/`, `DELETE starred/{id}/`; `GET, POST recent/`
- `GET, POST, PATCH folders/`, `POST folders/delete/`, `GET folders/entries/`, `GET folders/of/`, `POST folders/move/`, `POST folders/shortcuts/`, `DELETE folders/shortcuts/{id}/`
- `GET, POST reminders/`, `PATCH, DELETE reminders/{id}/`
- `GET tags/`: a list of texts, at most 5000
- `GET search/`: new `not_q`, `not_entities`, `created_by`, `not_created_by`, `folder`, `not_folder`, `name`, `not_name`, `limit`; the kind `destination`; every word has to be found, in any order
- `GET /api/users/@me/invites/`, `POST` and `DELETE /api/users/@me/invites/{invite}/`
- `users.settings` has the new keys `sidebar` and `notifications`
- Migrations 0053 and 0054. Jobs `notices.look` (every 5 minutes) and `notices.send`

## `docs/differences.md`

- Goes: "sidebar folders" in the row with managed proxies and billing.
- New: deleting a folder keeps what is in it. No mails for mentions and exposed keys. The palette also changes the project.
- New: after the update, people get mails about errors assigned to them, and about failing destinations that they have made. Each can switch them off.

## Likely to break in the round

**Compiler**
- `app/` imports `app-link`, `shortcut-help`, `lib/shortcuts`, `setProjectCalendar`, `toast.undo` and `MenuItems`/`MenuMore` from `ux/parts`; `own_dashboard` and `project_dashboard` from
  `ux/dashboards`; and `features/shell/nav.ts` needs the route of `ux/sql`. Without these branches it does not compile.
- `app/scene-panel.tsx` is used by `components/scene.tsx`, which other files of `app/` load again. Only inside of functions.
- `SideLink` casts a text to `LinkProps`; the generics of Base UI in `search-box.tsx`; `exactOptionalPropertyTypes` in `side-row.tsx`.
- The SQL of `folders.rs`, `notices.rs`, `sidebar.rs`, `search.rs` and `tags.rs` has never run.

**Merging**: `lib.rs` of `app-product` (also `dashboards`), and `accounts/mod.rs`, `me.rs`, `login.rs`, `tests/accounts/main.rs` and `endpoints.rs` with its number of endpoints (also `settings`).

**Tests**
- All that count buttons or links: the sidebar has a star and a menu at each page.
- `features/settings` as above. `e2e/settings.spec.ts` and `e2e/back-button.spec.ts` were read and should still fit.

**Pictures:** every one with the frame is different and has to be taken anew.
