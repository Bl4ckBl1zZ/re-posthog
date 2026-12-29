# Up to where PostHog was read

Last run: 2026-12-29.

| Source | Read up to | Date |
|---|---|---|
| PostHog/posthog | `91bf421c3992a75773e7b2a5194978f76b57fa22` | 2026-12-09, still the newest on 2026-12-29 |
| PostHog/posthog-js | `062f9f49cf88cf71b97d3148e3e28b92874b2600` | 2026-12-29 |
| PostHog/posthog-python | `e7ead438d3056b0b81ea889b00c0ca0627ed73c3` | 2026-12-29 |
| Changelog on posthog.com | [entry 3211](https://posthog.com/changelog?id=3211) | 2026-12-26 |
| Security advisories on posthog.com | PSA-2026-00003 | 2026-12-11 |

## Left to do

- Keys and passwords out of AI events before they are stored. PostHog
  [announced it](https://posthog.com/blog/posthog-attack-dec-2026) and has not published how. What is taken out
  cannot come back, so this waits for their list, or for a word of the owner.
- AI tools: calls to tools that were never given to the model ([changelog](https://posthog.com/changelog?id=3199)).
  Wait for the public code, to use the same property.
- AI costs: prices from the catalog of PostHog's gateway ([changelog](https://posthog.com/changelog?id=3200)). Tiers and
  long inputs are counted here already; compare the list of prices when the public code moves.
- Replay: styles cut into texts that come with separate changes of the page are not put together, only those of a whole
  page or of one change.
- `long_names_for_many_frames` in `crates/errors` runs out of its time on some Boxes. Find out why: it is ours, not
  PostHog's.
