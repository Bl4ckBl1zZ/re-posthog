# Lane `mcp`

**Nothing here was compiled, type-checked, run or tested.** Rust was only parsed by `rustfmt`; the web files were not even
parsed. Branch `ux/mcp`, based on master `2511ce5f`, code up to commit `f98c56ea` (after it only this file). The whole diff
was read once more at the end, the OAuth part twice as an attacker.

How it works: [ai.md](../../ai.md#mcp-server), [oauth.md](../../oauth.md). Every tool of PostHog: [compat/mcp.md](../../compat/mcp.md).

## State

| Part | State | |
|---|---|---|
| `/mcp` on 2026-07-28, stateless | done | Discover, headers checked against the body, `resultType`, `ttlMs`, `cacheScope`, error codes, Origin, progress; a closed stream stops the query |
| Older clients at the same address | done | 2025-11-25, 2025-06-18, 2025-03-26, 2024-11-05, also without a session |
| Project | done | `project_id`, then the address, then the choice on the consent page, then the only one; otherwise an error that lists them |
| Size | done | 28 tools and `exec`; 263 in all with `?tools=all`; `?features=`, `?readonly=true`, `?exclude_tools=` |
| Dangerous tools | done | `input_required` with a sealed `requestState`. Clients that cannot ask get the annotations, and `exec` wants `--confirm` |
| OAuth | done | CIMD, registration, `iss`, protected-resource metadata, step-up, rotation, reuse detection, connected apps |
| PostHog's own MCP server | partly | See the numbers, and "Not done" |
| `system.*` tables | partly | 25 tables and `information_schema`, only at `/query/` |

PostHog has 1,405 tools: **217 work, 66 fixed, 1,024 belong to a product that we do not have, 98 are not here** although we have
the product or nearly. 256 have the same name in our `/mcp`; 7 are our own (`query-run`, `event-definitions-list`,
`properties-list`, `query-llm-event`, `sql-variables-list`, `entity-search`, `query-events`). The numbers come from comparing
addresses in the source, so the round can change them.

## How to connect

The address is `https://<your server>/mcp`. The assistant opens a page of ours, where one signs in and chooses what it may do.
These steps come from search results of the clients' documentation. The pages themselves were not opened, and nothing was tried.

| Client | Steps | Source |
|---|---|---|
| Claude (web, desktop, phone) | Settings, Connectors, add a custom connector, paste the address, Connect | [remote MCP](https://claude.com/docs/connectors/custom/remote-mcp), [sign-in](https://claude.com/docs/connectors/building/authentication) |
| Claude Code | `claude mcp add --transport http analytics https://<your server>/mcp`, then `/mcp` in a session, or `claude mcp login analytics` (`--no-browser` over SSH) | [MCP](https://code.claude.com/docs/en/mcp) |
| Cursor | In `mcp.json`: `{"mcpServers": {"analytics": {"url": "https://<your server>/mcp"}}}`, then sign in from its MCP settings | [MCP](https://cursor.com/docs/mcp) |
| Codex | `codex mcp add analytics --url https://<your server>/mcp`, then `codex mcp login analytics` | [MCP](https://developers.openai.com/codex/mcp) |
| ChatGPT | Turn on developer mode, add a custom MCP server with the address and OAuth | [developer mode](https://developers.openai.com/api/docs/guides/developer-mode), [sign-in](https://developers.openai.com/plugins/build/managed-authorization) |

Not confirmed:
- **All:** whether the client speaks 2026-07-28 already, or shows the confirmation of `input_required`. If not, it is served as an
  older one. Exact names of menus.
- **Claude, ChatGPT:** they call from their own servers, so the address must be reachable from the internet with https. If they
  send an `Origin` that is not ours, they get 403; whether they send one was not found.
- **Claude Code:** signing in is not possible in `claude -p`; use a key there.
- **Cursor:** its redirect address changed from `cursor://…` to `http://localhost:8787/callback`, as
  [its forum](https://forum.cursor.com/t/oauth-redirect-uri-changed-from-cursor-to-http-localhost-for-streamable-http-mcp/165019) says. Both are allowed.
- **Codex:** the option `--url` of `mcp add`. An [issue](https://github.com/openai/codex/issues/20009) says that the desktop app does not take the tools of such servers.
- **ChatGPT:** its redirect address, and which plans have developer mode.

A personal API key as `Authorization: Bearer` goes on working everywhere that takes a header.

## Not done
- **35 tools of PostHog** for things that we nearly have. [compat/mcp.md](../../compat/mcp.md) says for each why not.
- `system.*` in saved insights and in the check of the SQL editor, and `system.groups`, `ingestion_warnings`, `logs_views`. The rows
  travel in the request, so a query with more than about 40 kB of them fails with a hint.
- No CORS besides the metadata: an MCP client that runs in a browser cannot connect.
- No page in the gallery.
- Known limit: within 10 seconds, the second use of a refresh token is taken for a repeated request, and the app stays connected.
  A thief who is faster than the app by less than that is not noticed, unless the old token comes again later.

## Same endpoint as another lane
A translation steps in only where no endpoint answers (404 or 405), so the real one wins by itself. Afterwards the translation can go.

| Lane | Endpoints |
|---|---|
| `flags` | `feature_flags/{id}/dependent_flags`, `bulk_delete`, `bulk_update_tags`. Their answers have to keep PostHog's fields |
| `data` | `POST event_definitions` |
| `dashboards` | `dashboard_templates/{id}`: theirs is PATCH, ours GET |
| `errors` | rules by kind, `tags`, `releases/{id}`, `query/…` |
| `replay` | `session_recording_playlists/…` goes to `session_recordings/playlists/…` |
| `ai` | `destinations/{id}/metrics`: ours is `hog_functions/{id}/metrics` |
| `settings` | `advanced_activity_logs`, `members/{user}/github_login` |

A trial merge with each pushed `ux/*` branch gave two conflicts: `crates/query/src/lib.rs` (`people`: keep both `mod` lines) and
`features/settings/routes.tsx` (`settings`: keep both routes).

**Shared files touched:** `crates/api/src/{lib,server,web}.rs`, `accounts/{access,change,http,keys,limits,login,mod}.rs`, `crates/query/src/{http,lib}.rs`,
`crates/deletion/src/tests.rs`, `tests/routes.rs`, `web/src/router.tsx`, `features/settings/{routes.tsx,sections.ts}`.

## Wanted from others
- **`ai`, `features/ai/mcp-page.tsx`:** the page says to make a key first. It should say: the address is enough and the assistant
  opens a page to sign in; the steps for each client from above; `?project_id=<this one>`, `?readonly=true`, `?features=` and
  `?tools=all`; a link to Settings, Connected apps; the key only as a second way, for programs without a browser.
- **`settings`, `scopes.ts`:** also `alert`, `dashboard_template`, `insight_variable` and `subscription`, which keys can now have.
- **Whoever owns `crates/migrate`:** `check/accounts.rs` has its own list of scope objects, without these four.
- **`sql`:** the editor could know the tables `system.*`.
- **`differences.md`:** the rows about `system.*`, about the MCP server and about signing in for apps change.
- **Orchestrator:** make `web/openapi.json` and `schema.d.ts` again. In the round, run
  `node tools/test/posthog-mcp.ts --url … --key phx_… --team 1`: it builds PostHog's server in Docker and calls every tool that reads.

## Where the first compile can fail
1. Borrows and `Send` around the async closures in `compat/query.rs` and `mcp/call.rs`, and the boxed call in `mcp.rs`.
2. `from_fn_with_state(..).layer(router)` and `head.clone()` in `compat/mod.rs`.
3. `caller_from!` with the query for apps in `access.rs`; the types of the two queries in `change.rs`.
4. Clippy: size of error types, complex types, unused imports.
5. SQL is only checked when it runs: each table of `system.rs`, and the ones in `accounts/oauth`.
6. Tests that count things: routes without a login, tables without a team, tools of a key.
7. Strict types in `features/oauth`.

# Second part (`integrate/mcp`, from `integrate-0.2.0`)
**Nothing here was compiled or tested yet.** Only `rustfmt` ran.

- **From the review:** a confirmation counts once (`mcp_confirmations`, migration 0074); client documents never come from a private
  network, whatever the settings allow; no personal key without a second factor that is due; `asks_for_more_rights` fits the new scopes.
- **New endpoints:** sums, context, impact, pattern differences and anomalies of logs; health, sums, attributes and trees of spans;
  one comment and comments of a whole project; `POST groups`; `experiments/{id}/session_event_deltas`.
- **New translations** in `crates/api/src/compat`: `log_alerts.rs`, `personal.rs` (reminders, home, folders, answers to comments),
  `experiments.rs`, `facts.rs` (trends, trust, changes, retention, week of a site, products), and more in `flags`, `other`, `errors`
  and `destinations`. They also answer `/api/reminders/` and `/api/user_home_settings/`, which name no project.
- **`/mcp`:** 59 more tools, 322 in all.

**The table:** 220 work by themselves, 12 by the tool's own code, 103 by a translation; 1035 are for products that we do not have, 35 are
not here. Eleven that ask for MCP and marketing analytics counted as working before, since their address is only `query/`.

**Differences that stay:** `mentions` of comments are UUIDs here and numbers at PostHog. The translations `bulk_delete`,
`bulk_update_tags` and `dependent_flags` have real endpoints now and are never asked.

**Where the first compile can fail:** the nested `concat!` in `accounts/comments.rs` and `compat/facts.rs`; async closures in
`compat/facts.rs`; lifetimes of closures in `logs/src/api/{summaries,around,anomalies}.rs` and `compat/experiments.rs`.
**Where the first run can:** SQL of ClickHouse in span trees and anomalies, HogQL with a CTE in `experiments/src/watching.rs`, HogQL of
`compat/{facts,experiments}.rs`, SQL of Postgres in `trending` and `most_viewed`.
