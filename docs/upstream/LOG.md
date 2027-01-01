# What was taken over from PostHog

Newest run first. One line for each change that was ported or put off, with a link to the original. Skipped ones are
counted by kind, and named only if somebody could miss them.

## 2027-01-01

40 commits of posthog-js and 16 of posthog-python. The public code of the server has not moved since 2026-12-09, and the
changelog and the advisories have nothing new.

Taken over:

- The server gives websites posthog-js 1.468.1: inputs with a password or a one-time code are hidden in recordings also
  when only their `autocomplete` says so ([#6368](https://github.com/PostHog/posthog-js/pull/6368)), and so is the value
  of ignored inputs ([#6358](https://github.com/PostHog/posthog-js/pull/6358)). Crawlers of Claude, Perplexity and Mistral
  send no events ([#6403](https://github.com/PostHog/posthog-js/pull/6403)), and heatmaps and the depth of scrolling no
  longer cause errors on the page ([#6357](https://github.com/PostHog/posthog-js/pull/6357),
  [#6402](https://github.com/PostHog/posthog-js/pull/6402)). 1.469.0 was less than a day old.
- The suites for SDKs use posthog-js 1.468.1, posthog-node 6.15.0, @posthog/ai 8.26.3 and posthog-python 8.21.1.

Read, and nothing to do here: the crawlers of Claude, Perplexity and Mistral are in our list of bots already.
`obscurePath` ([#6412](https://github.com/PostHog/posthog-js/pull/6412)) hides paths from blockers, and the proxy of the
customer has to read them, not the server. posthog-node can load flags with the identity of a workload instead of a key
([#6404](https://github.com/PostHog/posthog-js/pull/6404)): that needs a new way to sign in, whose server is not public.
`$mcp_response_bytes` is stored like any property, and there is no page for MCP here.

Taken off the list: styles that come in parts with separate changes of a recorded page. rrweb leaves a part that is not
complete as it is, tried with its own function, so the browser reads all parts as one.

Fixed, and ours: `long_names_for_many_frames` in `crates/errors` ran out of its time on busy machines. The name of a file
was made general again for each frame of a stack, also when all have the same one. Now it is done once for frames in a
row, and the test takes 11 s, not 18 to 20.

Put off: see "Left to do" in [STATE.md](STATE.md).

The round: all passed but `long_names_for_many_frames`, which is fixed above. Its part and the checks of the code ran
again with the fix and passed. The snapshot of the Boxes was gone and was made anew.

## 2026-12-29

40 commits of posthog-js, 18 of posthog-python, 21 entries of the changelog, and all advisories. The public code of the
server has not moved since 2026-12-09.

Taken over:

- Replay: a `<style>` that Safari cut into several texts is read as one, so that rules within `@media` stay there
  ([posthog-js#6298](https://github.com/PostHog/posthog-js/pull/6298)). Written anew for our player, which uses rrweb
  as published. A later change of one of the texts is not covered.
- AI tools: a column for the runs of a tool, next to the part that failed
  ([changelog](https://posthog.com/changelog?id=3199)).
- The server gives websites posthog-js 1.467.13, with the page's own rule for referrers
  ([#6332](https://github.com/PostHog/posthog-js/pull/6332)), Edge on phones named as Edge
  ([#6285](https://github.com/PostHog/posthog-js/pull/6285)) and less work for each event
  ([#6309](https://github.com/PostHog/posthog-js/pull/6309)). Newer ones were less than a day old.
- The suites for SDKs use posthog-js 1.467.13, posthog-node 6.13.5, @posthog/ai 8.26.0 and posthog-python 8.21.0.

Read, and here already: versions in flags as posthog-python now compares them
([#1414](https://github.com/PostHog/posthog-python/pull/1414)), several texts at once in flags
([#1449](https://github.com/PostHog/posthog-python/pull/1449)), tokens written to a cache in costs, skipping an optional
question of a survey, Edge on phones in the list of devices, embeddings of the Vercel AI SDK, and `Retry-After` for
browsers.

Checked against the advisories PSA-2025-00001 to PSA-2026-00003 and the security fixes in PostHog's public code from 1
to 9 December: requests to internal services, SQL, rights, queries of other projects, the proxy in the docs and the
workflows.

Put off: see "Left to do" in [STATE.md](STATE.md).

Skipped: 15 version bumps, 11 updates of dependencies, tests and docs, 25 changes that only concern the SDKs themselves
(React Native, Next.js, MCP and AI wrappers, speed), and of the changelog the workflow mails, evaluations and SDK news.

The round: all passed in the end. Two tests failed in it and passed when they ran again, without a change:
`long_names_for_many_frames` in `crates/errors` (failed twice on one Box, passed six times on another, and three times
on master) and `only_the_log_of_the_database_is_used` (once).
