# Lane `shell`: frame, sidebar, search, folders, notifications

The lane is merged, and v0.2.0 was compiled and tested as a whole. What each run showed is in the report of the round; what is not fully done stands in [LEFT.md](../LEFT.md), and differences that stay in [differences.md](../../differences.md).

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
| 10, names in place | done | `SceneHeader` of `parts`, on all pages of one thing |
| 11, menus in the sidebar | done | Dashboards: new, pinned. Replay: collections. Insights: new by type. Folders: "New…". All: open in new tab, copy link |
| 12, one menu | done | Project, organisation and account at the top left |
| 13, invites to you | done | Dot at the menu; join or decline there |
| 14, notifications | partly | Mails for errors assigned to you, failing destinations with a threshold, three weekly summaries, projects that send nothing, reminders and new members: all off until a person switches them on. Mails about mentions are on. Not: exposed keys (nothing here looks for them) |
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
| 43, Undo after deleting | done | After deleting insights, dashboards, flags, cohorts, actions, annotations, collections, destinations, exports, experiments, surveys, early access features, subscriptions, prompts, saved filters and views, reminders and comments. Alerts, holdouts, shared metrics and definitions ask before, as in PostHog |
| 46, private projects | done | "Who has access" in the menu: open to all or only to chosen people, with roles. `ProjectAccessPanel` is the same for the page of the settings |

Of 27 entries 22 are done, 3 partly (7, 14, 15), and 2 needed nothing (21, 22). 26, 27 and 31 are for their part in the frame.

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
