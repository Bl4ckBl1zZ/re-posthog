# Rules for every agent in this repo

Order of the owner, 2026-12-24: do all changes first, then test and build once.

1. **Write all changes first.** No build, no test run and no VM for a single change, also not a small one.
   Read the code, have a second agent read the diff, and hand the commit to whoever collects the round.
2. **Then one round.** One final commit, one build that all suites share, each thing tested once. The orchestrator
   starts it with the word "round". Nobody starts jobs before that.
3. **After the round, only what failed runs again**, with all fixes together. No repeat "to be sure" of what passed.
4. **Tests are still written with each change**, and none is skipped in the round without saying so.
5. **Nothing is built or heavily tested on the owner's PC.** Rounds run on Cubicle, one Box per job, with
   `tools/round` and `tools/dev/box-run`, within the agreed dollars ([how](docs/dev-machine.md#virtual-machines-on-cubicle)). Not on boat.dev any more.
6. When you hand over work, say plainly that it was not compiled or tested yet.

The run that keeps up with PostHog every 3 days works alone and starts its own round: [docs/upstream/RULES.md](docs/upstream/RULES.md).
