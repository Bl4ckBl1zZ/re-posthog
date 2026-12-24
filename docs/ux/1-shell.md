# UX flow differences: shell, navigation, sign-in, settings, sharing, tags, bulk edits

Read from code only on 2026-12-24. Nothing was run, built or opened in a browser.

- PostHog paths are below `ref/posthog/frontend/src` unless they start with `products/`. Ours are below `web/src`.
- **Reference is PostHog's classic shell** (sidebar with Apps / Files / Chat). The newer "Today" rail is behind the flag `today-rail-nav` and is not compared. If the owner's PostHog had that flag on, entries 1 to 8 and 11 would read differently.
- "Paid" marks what PostHog's frontend shows only with a paid feature. A self-hosted PostHog without a licence does not show it.
- KNOWN means that `docs/differences.md` names it, NEW that it does not.
- Kinds: MISSING, DIFFERENT FLOW, DIFFERENT DEFAULT, BETTER HERE.

## Counts

| | HIGH | MEDIUM | LOW | All |
|---|---|---|---|---|
| MISSING | 3 | 14 | 9 | 26 |
| DIFFERENT FLOW | 2 | 5 | 8 | 15 |
| DIFFERENT DEFAULT | 0 | 0 | 1 | 1 |
| BETTER HERE | 0 | 0 | 4 | 4 |
| All | 5 | 19 | 22 | 46 |

An entry with two kinds counts by its first one. HIGH: 1, 2, 3, 10, 16. MEDIUM: 4 to 9, 14, 17, 18, 23, 28, 30, 35, 39 to 43, 46.

## A. Navigation and shell

### 1. Changing the project loses your page
- In PostHog: open the project list, choose another project. You stay on the same kind of page: settings stay on the same section, `/feature_flags` stays there, an insight goes to the list of insights. Between environments of one project even the same insight stays open.
- Here: the same choice always goes to `/project/<id>`, so to Home (or "Install" without events). You then find the page again. The command palette does the same.
- Kind: DIFFERENT FLOW. Impact: HIGH with several projects or environments, else none. Effort: S, frontend only.
- Evidence: `lib/utils/kea-router.ts:168`, `lib/components/Account/ProjectSwitcher.tsx:83`. Ours: `app/switcher.tsx:45`, `app/command-palette.tsx:36`, `app/routes.tsx:98`.
- NEW

### 2. No starred items in the sidebar
- In PostHog: a star on each product row puts it under "Starred" on top; any insight, dashboard, flag or folder can be starred from its panel or the Files tab. Starred things can be dragged into another order and are in the empty search palette too.
- Here: the sidebar is a fixed list of all pages. An insight can be a favourite, which shows only on Home and in the filter of the list. A dashboard can be pinned, which marks it on Home. Flags, cohorts, experiments, playlists and pages cannot be kept anywhere.
- Kind: MISSING. Impact: HIGH. Effort: M, frontend and backend (a list per person).
- Evidence: `layout/panel-layout/navbar/tabs/NavTabProducts.tsx:50`, `layout/panel-layout/navbar/tabs/NavProductRow.tsx:60`, `lib/components/Scenes/SceneFile.tsx:98`. Ours: `app/shell.tsx:155`, `app/nav.ts:21`, `features/dashboards/home-page.tsx:60`.
- NEW

### 3. No recent items outside of Home
- In PostHog: the Files tab has "Recents" with the last 15 things of any kind (closed at first, the browser remembers it). The palette opens with the last 5 before you type.
- Here: only Home shows insights "Used last" and dashboards. Flags, recordings, cohorts, experiments and so on never show up as recent, and the palette shows none.
- Kind: MISSING. Impact: HIGH. Effort: M, frontend and backend (views of all kinds have to be stored).
- Evidence: `layout/panel-layout/navbar/tabs/navRecentsLogic.ts:6`, `lib/components/Search/searchLogic.tsx:53`. Ours: `features/dashboards/home-page.tsx:57`, `app/command-palette.tsx:49`.
- NEW

### 4. No folders (project tree)
- In PostHog: the Files tab is a tree of all objects in folders. Search it, filter by type or "Only my stuff", sort, make folders, rename, drag things, select several, "Move to...", "Create shortcut in...", delete, right-click for the same menu. Moving says "Moved" with Undo. Each object says in its panel in which folder it is and can be moved from there.
- Here: there are no folders at all. Objects are found by the list of their kind, tags and search.
- Kind: MISSING. Impact: HIGH for who sorts things in folders, else LOW; rated MEDIUM. Effort: L, frontend and backend.
- Evidence: `layout/panel-layout/navbar/tabs/NavTabFiles.tsx:95`, `layout/panel-layout/ProjectTree/menus/MenuItems.tsx:303`, `layout/panel-layout/ProjectTree/projectTreeDataLogic.tsx:861`, `lib/components/FileSystem/MoveTo/MoveTo.tsx:27`. Ours: no match for folder, move or tree of objects; `docs/differences.md`, "Not built": "sidebar folders".
- KNOWN

### 5. The sidebar cannot be adapted
- In PostHog: Home has a gear, "Customize sidebar": choose the starred products from a grid, choose the home page, and whether products you begin to use are starred by themselves. "All products" can be closed. Products that you do not star are out of sight.
- Here: about 22 entries in four groups, always all, in a fixed order.
- Kind: MISSING. Impact: MEDIUM. Effort: M, frontend, and backend if it should follow the person (S for a browser only).
- Evidence: `layout/panel-layout/navbar/tabs/CustomizeSidebarModal.tsx:19`, `layout/panel-layout/navbar/tabs/StarredProductsPicker.tsx:46`. Ours: `app/nav.ts:47`.
- NEW

### 6. The sidebar cannot be closed or made wider
- In PostHog: Ctrl+B or `[` closes it to icons, a click on an icon opens it over the page for once, and its edge can be dragged. Both are remembered.
- Here: 224 px wide on every screen from tablet size on. Below that it is a drawer.
- Kind: MISSING. Impact: MEDIUM (wide tables and dashboards on laptops). Effort: S, frontend only.
- Evidence: `layout/panel-layout/navbar/NavBar.tsx:74`, `lib/components/Shortcuts/shortcuts.ts:6`, `layout/panel-layout/navbar/NavBarResizeHandle.tsx:24`. Ours: `app/shell.tsx:68`.
- NEW

### 7. Home is another page, and cannot be chosen by each person
- In PostHog: the default Home is the "Launchpad": a box to ask the AI or search (Tab), pinned dashboards, recents and suggestions. Each person can choose Launchpad, a search page or the default dashboard of the project; the list of dashboards can also make one dashboard "your homepage".
- Here: Home has dashboards, insights used last, favourites, and below them the tiles of one dashboard. That dashboard is one for the whole project: "Show on the home page" changes it for everybody.
- Kind: DIFFERENT FLOW, and MISSING the choice per person. Impact: MEDIUM. Effort: M, frontend and backend.
- Evidence: `layout/scenes/HomepageConfiguration.tsx:18`, `scenes/project-homepage/ai-first/HomepageInput.tsx:156`, `products/dashboards/frontend/dashboards/DashboardsTable.tsx:296`. Ours: `features/dashboards/home-page.tsx:40`, `features/dashboards/dashboard-page.tsx:301`.
- NEW (the missing AI is KNOWN)

### 8. No keyboard shortcuts except for the palette
- In PostHog: `?` help, `]` side panel, `[` sidebar, `g p` projects, `g o` organisations, `g a` account, `g t` theme, `s q l` SQL editor, Ctrl+Alt+N new object on list pages, Ctrl+Alt+R refresh a dashboard, `e` edit a dashboard, Ctrl+Alt+F filter, Ctrl+Alt+1..9 tabs. Tooltips show them and the palette lists them.
- Here: Ctrl+K opens the palette, Ctrl+Enter runs SQL, and the player has Space, arrows and `f`. Nothing else.
- Kind: MISSING. Impact: MEDIUM (HIGH for keyboard users). Effort: M, frontend only.
- Evidence: `lib/components/Shortcuts/shortcuts.ts:3`, `layout/GlobalShortcuts.tsx:115`. Ours: `app/shell.tsx:38`, `features/replay/player/player.tsx:42`; these are all listeners for keys outside of single controls.
- NEW

### 9. No side panel next to a page
- In PostHog: a button at the title (or `]`) opens a panel at the right with "Actions" (folder, tags, who changed it, all actions of the object), "Discuss", "Activity logs" (paid) and AI. It stays open while you go on within the page, and `#panel=` in the address opens it, so a link can point to it.
- Here: actions are in a "More" menu at the title, history of an insight is a panel of its own and of a flag a tab.
- Kind: DIFFERENT FLOW. Impact: MEDIUM. Effort: M, frontend only; what is in it is entries 4, 39, 40 and 41.
- Evidence: `layout/navigation-3000/sidepanel/sidePanelLogic.tsx:194`, `layout/navigation-3000/sidepanel/sidePanelStateLogic.tsx:119`, `layout/scenes/components/SceneTitlePanelButton.tsx:110`. Ours: `features/insights/dialogs.tsx:117`, `features/flags/flag-page.tsx:95`.
- NEW

### 10. Names are not edited in place
- In PostHog: click the title of an insight, dashboard, cohort and so on, type, press Enter or click away: saved. The same for the description below.
- Here: More, "Name, description and tags", change it in a dialog, Save.
- Kind: DIFFERENT FLOW (1 click against 3). Impact: HIGH. Effort: S to M, frontend only.
- Evidence: `layout/scenes/components/SceneTitleSection.tsx:369`. Ours: `features/dashboards/dashboard-page.tsx:292`, `features/insights/insight-page.tsx:235`, `features/dashboards/dialogs.tsx:168`.
- NEW

### 11. No menus on sidebar entries, and no "New" there
- In PostHog: starred products have a menu: "Dashboards" lists pinned dashboards, "Session replay" lists saved filters and playlists. The menu of a folder has "New..." with every kind of object. All starred things and files have "Open link in new browser tab" and "Copy link address".
- Here: an entry only opens its page. The browser's own menu of links does the last two. New things are made from the list page or by the palette.
- Kind: MISSING. Impact: LOW. Effort: M, frontend only.
- Evidence: `layout/panel-layout/ProjectTree/menus/MenuItems.tsx:152`, `layout/panel-layout/menus/NewMenu.tsx:33`. Ours: `app/shell.tsx:155`.
- NEW

### 12. Organisation, project and account are in other places
- In PostHog: one menu top left holds all: project (list, new, settings), invite members, organisation (list, new, settings, open invites to you), account, log out.
- Here: top left has environments, projects, organisations and "New ..." in one list with one search. Account, API keys, theme and sign out are bottom left. "Invite members" and settings are not in either menu: Settings, "Members and invites", "Invite someone".
- Kind: DIFFERENT FLOW. Impact: LOW, for inviting MEDIUM once; rated LOW. Effort: S, frontend only.
- Evidence: `lib/components/Account/NewAccountMenu.tsx:238`. Ours: `app/switcher.tsx:47`, `app/account-menu.tsx:51`.
- NEW

### 13. Invites to you are not shown in the app
- In PostHog: who is signed in and was invited to another organisation sees a dot at the account menu, and the invite in the list of organisations. One click opens it.
- Here: only the link in the mail works.
- Kind: MISSING. Impact: LOW. Effort: S, frontend and backend.
- Evidence: `lib/components/Account/OrgSwitcher.tsx:147`, `lib/components/Account/pendingInvitesLogic.ts:41`. Ours: no `pending_invites` in `web/src` apart from generated types; `app/switcher.tsx:68`.
- NEW

### 14. No notifications, and no choice of mails
- In PostHog: Settings, Notifications chooses mails: weekly digest, failed pipelines with a threshold, issue assigned to you, weekly summaries of errors and web analytics, mentions, exposed keys. Settings, Reminders makes one-off or repeated reminders. The bell in the sidebar is behind the flag `real-time-notifications`, so it is not counted.
- Here: there is no such page. Alerts and subscriptions are set up one by one.
- Kind: MISSING. Impact: MEDIUM. Effort: L, frontend and backend.
- Evidence: `scenes/settings/user/UpdateEmailPreferences.tsx:603`, `scenes/settings/SettingsMap.tsx:3168`. Ours: `features/settings/sections.ts:11` (no entry; no `notification_settings` in the app).
- NEW

### 15. No help menu
- In PostHog: Help in the sidebar (`?`) has documentation, status, changelog, health, exports and, for staff, the instance panel.
- Here: nothing of it. "Instance" is an entry of its own for who runs the server. Version and commit are in the account menu.
- Kind: MISSING. Impact: LOW. Effort: S, frontend only.
- Evidence: `lib/components/HelpMenu/HelpMenu.tsx:139`. Ours: `app/account-menu.tsx:36`.
- NEW

## B. Search and command palette

### 16. The palette does not find persons and groups
- In PostHog: type an e-mail address, a name or an id in Ctrl+K and the person is in the results. Groups too.
- Here: kinds such as dashboards, insights, flags, cohorts and issues are searched, but neither persons nor groups. Go to Persons and search there.
- Kind: MISSING. Impact: HIGH (looking up one user is a daily task). Effort: S, frontend only if the search of the list of persons is used, as PostHog does.
- Evidence: `lib/components/Search/searchLogic.tsx:549`, `lib/components/Search/searchLogic.tsx:505`. Ours: `features/dashboards/search.ts:28`.
- NEW

### 17. No filters in the search
- In PostHog: `is:dashboard createdBy:me revenue`, `in:"Growth"`, `name:`, with `-` to leave out, and suggestions while typing. "See all 12 dashboards" goes on with one kind, "View all feature flags" opens the list with your words.
- Here: words only, and at most 6 hits of each kind with no way to the others.
- Kind: MISSING. Impact: MEDIUM. Effort: M, frontend and backend.
- Evidence: `lib/components/CommandKSearch/COMMAND_K_SEARCH_UX.md:152`, `lib/components/CommandKSearch/commandKFilterOptions.tsx:40`. Ours: `features/dashboards/search.ts:56`.
- NEW

### 18. Hits cannot be opened in a new tab
- In PostHog: Ctrl+Enter opens the hit in a new tab.
- Here: hits are actions and not links, so neither Ctrl+Enter, Ctrl+click nor the middle button do that. The same in the project switcher.
- Kind: MISSING. Impact: MEDIUM. Effort: S, frontend only.
- Evidence: `lib/components/CommandKSearch/commandKSearchLogic.tsx:942`. Ours: `components/search-list.tsx:80`, `app/command-palette.tsx:26`.
- NEW

### 19. Settings are found by page and not one by one
- In PostHog: the palette and a search box above the settings menu find each setting by its title ("Date & time") and go to it on its page, by an anchor.
- Here: the palette finds the 14 pages of settings by keywords, such as "time zone". There is no search on the settings pages, and no anchor to a single setting.
- Kind: DIFFERENT FLOW. Impact: LOW, since there are few pages. Effort: S, frontend only.
- Evidence: `scenes/settings/Settings.tsx:279`. Ours: `features/settings/nav.ts:18`, `features/settings/layout.tsx:27`.
- NEW

### 20. The palette misses "Log out" and most of "Create new"
- In PostHog: it has "Log out", every kind of new object, each type of insight ("New Funnel insight"), and a blank SQL query in a new tab.
- Here: New insight, action, cohort, destination, experiment and survey. A new dashboard, flag, playlist, annotation and early access feature are missing, and so is signing out.
- Kind: MISSING. Impact: LOW. Effort: S, frontend only.
- Evidence: `lib/components/Search/searchListItems.tsx:166`, `lib/components/Search/searchListItems.tsx:253`. Ours: `features/flags/nav.ts:5`, `features/dashboards/nav.ts:5` (no `commands`), `app/command-palette.tsx:52`.
- NEW

### 21. The palette switches projects
- In PostHog: Ctrl+K cannot change the project; that is `g p` or the menu.
- Here: all projects of the organisation are in the palette.
- Kind: BETTER HERE. Impact: LOW. Effort: -.
- Evidence: `lib/components/Search/searchListItems.tsx:252` (only "Log out"). Ours: `app/command-palette.tsx:53`.
- NEW

## C. Sign-in, reset, invite, first steps

### 22. Address and password on one page
- In PostHog: type the address, press Continue, then the password opens below it, as the server looks first if this address signs in otherwise. It remembers how you signed in last.
- Here: both boxes at once. One step less.
- Kind: BETTER HERE. Impact: LOW. Effort: -.
- Evidence: `scenes/authentication/auth/steps/EmailStep.tsx:58`. Ours: `features/auth/sign-in.tsx:77`.
- NEW

### 23. No passkey, Google, GitHub or SSO
- In PostHog: buttons for each provider that is set up, and passkeys for signing in and as second factor.
- Here: password and authenticator app or backup code only.
- Kind: MISSING. Impact: MEDIUM for who used them: a longer way at each sign-in. Effort: L, frontend and backend.
- Evidence: `scenes/authentication/auth/steps/EmailStep.tsx:74`, `scenes/authentication/login-2fa/Login2FA.tsx:77`. Ours: `features/auth/sign-in.tsx:45`.
- KNOWN

### 24. An ended session keeps your page
- In PostHog: the first refused request signs you out and leads to the page for signing in. What you typed is gone.
- Here: a dialog asks for the password over the open page. What you typed stays, and requests that waited go on.
- Kind: BETTER HERE. Impact: LOW. Effort: -.
- Evidence: `lib/logic/apiStatusLogic.ts:249` (it has a dialog for the password too, but for sensitive changes only). Ours: `app/sign-in-again.tsx:12`.
- NEW

### 25. No strength of a password while typing
- In PostHog: a bar and a hint show how good the new password is.
- Here: "At least 8 characters", and the server says no after sending.
- Kind: MISSING. Impact: LOW. Effort: S, frontend only.
- Evidence: `scenes/authentication/invite-signup/InviteSignupForm.tsx:207`. Ours: `features/auth/new-password.tsx:4`.
- NEW

### 26. A new project starts with one page and not with a tour
- In PostHog: a new project leads into onboarding: choose products, install the SDK for them, set each product up (recording, domains, alerts), invite others. Later a "Quick start" list on the pages (`g s`) shows what is left. Until it is done or skipped, you are sent back to it.
- Here: "Install and token" with tabs for SDKs, which says by itself when the first event has come. Other pages have an empty state and no list of steps.
- Kind: DIFFERENT FLOW. Impact: LOW (once for each project). Effort: L, frontend and some backend.
- Evidence: `scenes/sceneLogic.tsx:1145`, `scenes/onboarding/flows/control/sharedSteps.tsx:67`, `lib/components/ProductSetup/useProductSetupButton.ts:54`. Ours: `app/routes.tsx:104`, `features/settings/install-page.tsx:24`.
- NEW

### 27. A new project has a page instead of a dialog
- In PostHog: a dialog over the page asks for the name, and says while you type that the name is taken.
- Here: the choice leaves the page for `/new-project`. New environments and organisations are dialogs.
- Kind: DIFFERENT FLOW. Impact: LOW. Effort: S, frontend only.
- Evidence: `lib/components/Account/ProjectSwitcher.tsx:63`, `scenes/project/isProjectNameTaken.ts:11`. Ours: `app/switcher.tsx:82`.
- NEW

## D. Settings: how they work

### 28. Settings are saved by a button and not at once
- In PostHog: most settings are saved as soon as you change them (IP addresses, autocapture, internal users, path cleaning, first day of the week, rights of members), with a message. A new time zone or first day of the week is asked for first. Some, such as names, have a Save button.
- Here: every form waits for "Save changes", and leaving with changes asks "Leave without saving?". One panel saves all of its fields together. Switches for sharing are saved at once, so both ways exist.
- Kind: DIFFERENT FLOW. Impact: MEDIUM: who expects PostHog flips a switch and goes, and is stopped by the question. Effort: M, frontend only. It is a choice: ours protects against mistakes.
- Evidence: `scenes/settings/environment/AutocaptureSettings.tsx:45`, `scenes/settings/environment/IPCapture.tsx:12`, `scenes/settings/environment/TestAccountFiltersConfig.tsx:82`, `scenes/settings/environment/TimezoneConfig.tsx:56`. Ours: `features/settings/environment-form.tsx:105`, `components/unsaved-guard.tsx:17`.
- NEW

### 29. A new time zone is saved without a question
- In PostHog: a dialog says that past data moves to other days, and has to be confirmed.
- Here: a line below the box says it, and Save does it.
- Kind: DIFFERENT FLOW. Impact: LOW. Effort: S, frontend only.
- Evidence: `scenes/settings/environment/TimezoneConfig.tsx:57`. Ours: `features/settings/project-page.tsx:128`.
- NEW

### 30. Settings of products are in other places, and many are missing
- In PostHog: Settings has a section for each product, and the product pages show the same section as a tab.
- Here: 14 pages. Recording settings are in Settings as well.
- Missing in the app, though PostHog has them without a flag: chart colour themes as a setting (paid) (here they are made from "Colours" of a dashboard), base currency, custom channel types, data attributes, extra bots, bounce rate, person "last seen", defaults for experiments (method, confidence level, smallest effect, time of the calculation), defaults for flags (persistence, question before a change, required tags, default conditions), default look of surveys, "Apply the internal user filter to all existing insights".
- Kind: MISSING. Impact: MEDIUM: the defaults for flags and experiments save steps at each new one. Effort: M in all, S for each; frontend, and backend where a value is not used yet.
- Evidence: `scenes/settings/SettingsMap.tsx:1505`, `scenes/settings/SettingsMap.tsx:411`, `scenes/settings/SettingsMap.tsx:2021`, `scenes/settings/SettingsMap.tsx:1110`, `scenes/settings/SettingsMap.tsx:1224`, `scenes/settings/SettingsMap.tsx:1941`, `scenes/settings/environment/ApplyTestAccountFilterToExistingInsights.tsx:31`. Ours: `features/settings/sections.ts:11`, `features/dashboards/colors-dialog.tsx:121`.
- NEW, except bots and bounce rate, which are KNOWN

### 31. Small settings that are missing
- In PostHog: logos of projects and organisations and a picture of yourself, tags of projects that group the list, moving a project to another organisation, the organisation ID to copy, a notice for all members, telling members when somebody joins.
- Here: none of them. Projects have two letters.
- Kind: MISSING. Impact: LOW. Effort: S each, moving a project M; frontend and backend.
- Evidence: `scenes/settings/project/ProjectNameAndLogo.tsx:134`, `scenes/settings/SettingsMap.tsx:2478`, `scenes/settings/SettingsMap.tsx:2620`, `lib/components/Account/ProjectSwitcher.tsx:178`. Ours: `app/switcher.tsx:16`, `features/settings/project-page.tsx:47`.
- NEW

## E. Members, keys and account

### 32. One invite at a time
- In PostHog: up to 20 addresses in one dialog, each with a role, a name and (paid) projects, and one message for all.
- Here: one address and a role, then a dialog that says "Invite sent", then again. No message and no choice of projects.
- Kind: MISSING. Impact: MEDIUM for who builds up a team, seldom after that; rated LOW. Effort: S to M, frontend; backend for message and projects.
- Evidence: `scenes/settings/organization/InviteModal.tsx:32`, `scenes/settings/organization/InviteModal.tsx:383`. Ours: `features/settings/members-page.tsx:368`.
- NEW

### 33. The link of an invite is shown once
- In PostHog: the table of open invites has the link of each to copy, at any time.
- Here: the link is shown once after making it, and only if you asked for it or the server has no mail. Lost it? Make another invite. There is no "send again".
- Kind: DIFFERENT FLOW (on purpose, safer). Impact: LOW. Effort: M, backend (only a hash seems to be kept; not checked).
- Evidence: `scenes/settings/organization/Invites.tsx:26`. Ours: `features/settings/members-page.tsx:395`.
- NEW

### 34. The list of members has less
- In PostHog: search, "Last logged in", project access of each person with a dialog to change it, download as CSV, and a list of what a person owns before you remove them.
- Here: a table that can be sorted, with role, second factor and joined. No search and no last sign-in. In return an administrator can make a link for a new password, which PostHog's members page does not have.
- Kind: MISSING, the link BETTER HERE. Impact: LOW. Effort: S to M, frontend and backend.
- Evidence: `scenes/settings/organization/Members.tsx:304`, `scenes/settings/organization/Members.tsx:280`, `scenes/settings/organization/Members.tsx:228`. Ours: `features/settings/members-page.tsx:162`, `features/settings/members-page.tsx:175`.
- NEW. That there are no roles and no access per object is KNOWN. Who is in a private project is entry 46.

### 35. API keys cannot be changed or renewed
- In PostHog: click a key to change its name, description, scopes and projects. "Roll" gives it a new value and keeps the rest. It can expire. A preset fills in the scopes for a use, such as an MCP server, and scopes can be searched. A key can be limited to some organisations or projects.
- Here: make and delete. Each change means a new key and changing it everywhere. No expiry, no limit to projects.
- Kind: MISSING. Impact: MEDIUM for who uses keys. Effort: M, frontend and backend.
- Evidence: `scenes/settings/user/PersonalAPIKeys.tsx:437`, `scenes/settings/user/PersonalAPIKeys.tsx:438`, `scenes/settings/user/PersonalAPIKeys.tsx:288`, `scenes/settings/user/PersonalAPIKeys.tsx:199`. Ours: `features/settings/keys-pages.tsx:97`, `features/settings/keys-pages.tsx:213`.
- NEW

### 36. A new API key has full access unless you change it
- In PostHog: no scope is chosen at first, and the key cannot be made without a choice. Full access is a preset with a warning.
- Here: "Full access" is chosen already, without a warning.
- Kind: DIFFERENT DEFAULT. Impact: LOW, but it is a matter of safety. Effort: S, frontend only.
- Evidence: `scenes/settings/user/PersonalAPIKeys.tsx:238`, `scenes/settings/user/personalAPIKeysUtils.tsx:78`. Ours: `features/settings/keys-pages.tsx:46`.
- NEW

### 37. Replacing the project token needs one click
- In PostHog: you type RESET first.
- Here: a question with one button, though it stops all apps from sending.
- Kind: DIFFERENT FLOW. Impact: LOW. Effort: S, frontend only (`typeToConfirm` exists).
- Evidence: `scenes/settings/environment/TeamSettings.tsx:53`. Ours: `features/settings/install-page.tsx:105`.
- NEW

### 38. Signing out another browser is not asked for
- In PostHog: a question first. The list also has place and way of signing in.
- Here: at once, for one and for "everywhere else".
- Kind: DIFFERENT FLOW. Impact: LOW. Effort: S, frontend only.
- Evidence: `scenes/settings/user/LoginSessions.tsx:25`. Ours: `features/settings/security-page.tsx:220`.
- NEW

## F. Activity, comments, tags, bulk edits, sharing

### 39. The activity log says less and cannot be searched
- In PostHog (paid): each object has "Activity" in the side panel, with sentences that say what changed from what to what, a diff and a link to the entry. The page of all activity filters by time, person, kind, action and field, exports CSV and Excel, and can send new entries to a destination.
- Here: Settings, Activity is one table for the organisation with a filter by kind, which is not in the address. It names the fields that changed and not their values. What it names is no link. Only administrators see it. Insights and flags have a short history of their own; dashboards, cohorts, actions, experiments and surveys have no list of who changed what on their page.
- Kind: DIFFERENT FLOW, partly MISSING. Impact: MEDIUM ("who changed this chart, and what was it?"). Effort: M, frontend; backend for old and new values.
- Evidence: `layout/navigation-3000/sidepanel/panels/activity/SidePanelActivity.tsx:208`, `lib/components/ActivityLog/ActivityLogRow.tsx:51`, `scenes/audit-logs/BasicFiltersTab.tsx:40`, `scenes/audit-logs/AdvancedActivityLogFiltersPanel.tsx:33`. Ours: `features/settings/activity-page.tsx:66`, `features/insights/dialogs.tsx:125`, `features/flags/history.tsx:47`.
- NEW

### 40. No comments and discussions
- In PostHog: "Discuss" in the side panel on insights, dashboards, flags, experiments, cohorts, persons, issues, surveys and lists: write, answer, mention somebody (they get a mail), react, make a comment a task and tick it off.
- Here: nothing. Only the comment when an experiment ends.
- Kind: MISSING. Impact: MEDIUM in a team, none alone. Effort: L, frontend and backend.
- Evidence: `layout/navigation-3000/sidepanel/panels/discussion/SidePanelDiscussion.tsx:90`, `lib/components/Comments/CommentComposer.tsx:155`. Ours: no match in `features` outside of experiments.
- KNOWN

### 41. Tags are typed as text, without suggestions
- In PostHog: click the tags of an object, type, choose from the tags of the project; saved at once.
- Here: on dashboards and definitions a text box with commas inside a dialog or form; on flags and insights a box with chips. None of these four suggests the tags that exist, so "Growth" and "growth" come about easily. Only issues offer existing tags. Actions carry tags in the data, but no page edits them; cohorts, experiments and surveys have none.
- Kind: DIFFERENT FLOW. Impact: MEDIUM. Effort: S to M; frontend, and backend for a list of all tags.
- Evidence: `lib/components/Scenes/SceneTags.tsx:23`, `lib/components/Scenes/SceneTags.tsx:45`. Ours: `features/dashboards/dialogs.tsx:185`, `features/definitions/definition-panel.tsx:119`, `features/flags/flag-form.tsx:90` (`options={[]}`), `features/errors/issue-page.tsx:195`.
- NEW

### 42. Few bulk actions in lists
- In PostHog: tick rows, or Shift+click for a range, or the box in the header for the page. Then: insights: tags, delete. Dashboards: tags, move to a folder, delete. Flags: tags, copy to other projects, archive, delete. Definitions of events: tags, verify, hide. Experiments: tags. Recordings: add to a playlist, mark as watched or not, delete.
- Here: dashboards: delete. Issues: resolve, suppress, reopen, assign, merge. Recordings: delete. Insights, flags, definitions, experiments, cohorts and surveys have no boxes. Boxes have no Shift+click and no box in the header; dashboards have a button "Select all".
- Kind: MISSING. Impact: HIGH when tidying up, seldom daily; rated MEDIUM. Effort: M, frontend; backend for tags of many at once, unless they are sent one by one.
- Evidence: `products/product_analytics/frontend/insights/savedInsights/SavedInsights.tsx:502`, `products/dashboards/frontend/dashboards/DashboardsTable.tsx:350`, `scenes/feature-flags/FeatureFlags.tsx:835`, `scenes/data-management/events/EventDefinitionsTable.tsx:328`, `lib/lemon-ui/LemonTable/useBulkSelection.ts:139`, `scenes/session-recordings/playlist/SessionRecordingsPlaylistSettings.tsx:504`. Ours: `features/dashboards/dashboards-page.tsx:88`, `features/errors/issues-page.tsx:255`, `features/replay/list-page.tsx:90`; `PickBox` is used in these three files only.
- NEW

### 43. Undo after deleting is only for insights and dashboards
- In PostHog: deleting an insight, dashboard, flag, cohort, action, annotation, playlist, destination or experiment shows a message with "Undo".
- Here: insights and dashboards have Undo, and dashboards a list "Recently deleted". A flag can be restored from its menu. The others ask first and then it is gone (cohort, action, annotation, playlist, destination, experiment, survey).
- Kind: MISSING, "Recently deleted" BETTER HERE. Impact: MEDIUM. Effort: M, frontend, and backend where rows are really deleted.
- Evidence: `lib/utils/deleteWithUndo.tsx:10`, `models/cohortsModel.ts:388`, `models/annotationsModel.ts:188`, `products/actions/frontend/utils/deleteAction.tsx:51`. Ours: `components/toast.tsx:11`, `features/insights/insight-page.tsx:194`, `features/dashboards/dashboard-page.tsx:176`, `features/surveys/survey-actions.tsx:140`, `features/destinations/destination-page.tsx:201`.
- NEW

### 44. The sharing dialog has no preview, size or template link
- In PostHog: a preview of the shared page inside the dialog, width and height for link and embed, a link that opens the same insight as a template in another project, and code to embed or fetch it.
- Here: link, embed code, look and passwords. The embed is 100 % wide and 600 high; you change it in the code by hand.
- Kind: MISSING. Impact: LOW. Effort: S for preview and size, frontend only.
- Evidence: `lib/components/Sharing/SharingModal.tsx:481`, `lib/components/Sharing/SharingModal.tsx:475`, `lib/components/Sharing/SharingModal.tsx:533`. Ours: `features/dashboards/sharing-dialog.tsx:82`.
- NEW

### 45. Passwords and a new link for shared pages
- In PostHog: passwords for shared pages are behind the flag `password-protected-shares` and paid. The dialog has no button for a new link.
- Here: both are there for everybody, with a question before the old link stops.
- Kind: BETTER HERE. Impact: LOW. Effort: -.
- Evidence: `lib/components/Sharing/SharingModal.tsx:143`. Ours: `features/dashboards/sharing-dialog.tsx:97`, `features/dashboards/sharing-dialog.tsx:147`.
- NEW

### 46. Who may open a private project cannot be set in the app
- In PostHog (paid): the settings of a project have access control: open to all or only to chosen members, and which. The table of members shows and changes it too.
- Here: private projects work in the server, and its API adds and removes members, but no page uses that or makes a project private. It needs a call of the API.
- Kind: MISSING. Impact: MEDIUM for who has private projects, else none. Effort: S to M, frontend only.
- Evidence: `scenes/settings/organization/Members.tsx:228`. Ours: `crates/api/src/accounts/projects.rs:475`, `:506` and `:547` (list, add, remove); the web app reads the list only to offer people to assign issues to, `features/errors/parts.tsx:99`; `features/settings/project-page.tsx:47` has no such panel.
- NEW

## The same in both

Checked, and no difference in the steps that matters:

- Ctrl+K opens and closes the palette; arrows, Enter and Escape work the same.
- Sign in with a second factor: a second step with one box, which takes backup codes too, and a way back to another account.
- Forgotten password: address, a mail, a new password.
- An invite: for a new person name and password with the address fixed, for a signed-in person one button to join, and a message if the invite is for another address.
- Theme: light, dark or that of the system, kept with the person.
- Old PostHog links are led to the matching page here (`app/redirects.ts`).
- Deleting a project or organisation: type its name.
- Second factor: scan or type the key, confirm a code, get backup codes; turn off; make new codes. An organisation can require it, and members are stopped until it is set up.
- Active sessions: list, sign out one or all others.
- Sharing of insights and dashboards: a switch that is saved at once, link, embed code, title, name of the app, legend, numbers below the chart, theme for dashboards.
- Project token and host with a button to copy. Internal users and path cleaning have the same fields and a box to try a path.
- Filters of the lists of insights, flags and issues are in the address, and so can be shared and reloaded.

## Not settled

1. Which navigation the owner used. If `today-rail-nav` was on, the reference is another one: a rail with panes, pins and a "Today" page.
2. Entry 33: whether our server could show the link again was not checked in the backend. The effort for the backend is an estimate in all entries.
3. Entry 43: PostHog's list is of files that call `deleteWithUndo`; not every menu item was followed.
4. Paid parts (activity log, project access, password of a share) are in PostHog's cloud and licensed versions. What the owner's server showed is unknown.
5. Looks, timing and phone layouts were not compared, as nothing was run.

## Not covered

- PostHog's "Today" navigation, billing, SSO, SCIM, OAuth apps, managed proxies, the toolbar and the AI chat, since they are behind flags, cloud only or KNOWN as not built.
- Settings of single products in depth (recordings, logs, errors, surveys): only whether they exist and where.
- Access control pages (roles, access per object): KNOWN as not built, not walked through.
