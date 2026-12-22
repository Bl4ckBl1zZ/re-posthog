# Plan

Owned by the orchestrator. Enough to resume from after an interruption.
Shared rules for agents: [docs/agent-rules.md](docs/agent-rules.md).

## State
Phase 0 in progress. Started 2026-12-22.

| Task | Owner | Status | Depends on | Runs on |
|---|---|---|---|---|
| P0.1 Machine setup and dev tools | agent | running (resumed after a stop) | - | the PC |
| P0.2 SDK wire formats and fixtures | agent | running (resumed after a stop) | - | the PC |
| P0.3 Migration inventory | agent | running (resumed after a stop) | - | the PC |
| P0.4 Current stack measurements | orchestrator | volume done; RAM/CPU per container missing | user | Dokploy CLI |
| P0.5 Architecture, skeleton, traits, schemas, CI | orchestrator | docs/architecture.md drafted; rest waits | P0.1-P0.3 | the PC |
| Phase 1 lanes A-H | - | waiting | P0.5 green | - |

## Machine facts (measured 2026-12-22)
- WSL distro `rewrite` (Ubuntu 24.04, systemd), disk in `C:\Users\user\rewrite\wsl`
- References in `C:\Users\user\rewrite\ref`: posthog 91bf421c, posthog-js
  ac91809b, posthog-python 4b57eac8. `ee/` excluded by sparse checkout.
- Other distros and all existing boat VMs belong to other work: never touch

## Decisions
1. Repo: the existing private, empty `re-posthog`.
2. Docker Engine inside `rewrite`, not Docker Desktop: Desktop runs its own
   2 GB VM outside WSL. A separate daemon also isolates this job.
3. "Never run the dev server" (user's global rule) applies: UI tests run
   against the built binary.

   the slot tool admits heavy jobs by free Windows RAM instead.

## Release and cutover
- The user relies on logs, traces and AI features (v3). Production cutover waits
  until v3 covers them. v1 and v2 can still be released and run in mirror mode.
- The user asked on 2026-12-22 to hear back once this can fully replace the
  PostHog deployment. That needs v3, so v3 follows v2 without asking again.
- Come back earlier only for a decision that is the user's. Still needing
  explicit approval, each separately: mirror, copy and cutover against
  production, any change to production, passing the boat cap.
- Production is arm64: test on real arm64 before cutover, not only emulation.

## Waiting on the user

## boat.dev
`boat create`. Extra starts are off; keep them off.
At 2026-12-22 the account had 1,233 h left until 2027-01-08, and other work had
used about 245 h in the last 24 h. Check the 200 h reserve before every start.
