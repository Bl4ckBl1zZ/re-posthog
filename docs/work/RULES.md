# How we work now (since 2026-12-23 02:00)

Speed first. No pull requests, no waiting for CI, no review rounds, no planted bugs, no soak runs.

- Work in your worktree on a branch from `origin/master`. When it compiles and the tests of
  your own part pass, run `git pull --rebase origin master` and `git push origin HEAD:master`.
  Push small and often. Nobody approves it.
- Conflicts in `Cargo.lock`, `web/openapi.json`, `web/src/api/schema.d.ts`: take either side, then
  regenerate (`tools/generate-api`) and commit. You may add dependencies and routes yourself.
- Edit files outside your part only if you must, and keep it small.
- Migrations: use the number you were given.
- Write the tests that show the feature works (success, bad input, no access, other project).
  Run only the tests of your own part. If a test of somebody else fails, say so and go on.
- One heavy job at a time per lane: `wsl -d rewrite -e dev run --mem 3 <lane> <worktree> -- <cmd>`.
- Never touch production, never put real data or secrets into the repo, never read or copy `ee/`.
  Delete only what you made. Never run the dev server.
- Report in a few lines: what works, what does not.
