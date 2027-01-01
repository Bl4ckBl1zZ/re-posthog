# Up to where PostHog was read

Last run: 2027-01-01.

| Source | Read up to | Date |
|---|---|---|
| PostHog/posthog | `91bf421c3992a75773e7b2a5194978f76b57fa22` | 2026-12-09, still the newest on 2027-01-01 |
| PostHog/posthog-js | `c257859e2fe81e03f45987aa2a33dd628125e071` | 2027-01-01 |
| PostHog/posthog-python | `f4620bae63894a15cedd4b1953f21883207e98b6` | 2027-01-01 |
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
- Flags: the SDKs can send smaller `$feature_flag_called` events, and now keep the properties that the filter for test
  accounts reads ([posthog-js#6411](https://github.com/PostHog/posthog-js/pull/6411)). The server would have to offer both
  the switch and the list `minimalFlagCalledEventsKeep`. Wait for the public code of the list. Until then whole events are sent.
- `long_names_for_many_frames` in `crates/errors` runs out of its time on some Boxes. Find out why: it is ours, not
  PostHog's.
