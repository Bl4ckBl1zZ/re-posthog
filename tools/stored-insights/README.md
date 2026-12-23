# Stored insights

Checks that the insights somebody has in PostHog survive the move.

    node tools/stored-insights/collect.mjs <posthog> > typescript.json
    python -I tools/stored-insights/collect.py <posthog> typescript.json > found.json
    python -I tools/stored-insights/corpus.py found.json > fixtures/insights/stored.json

`<posthog>` is a checkout of PostHog. The first two find the insights in its tests, stories,
templates and mocks. They read the code without running it, and stay out of `ee/`. The third
keeps one of those that differ only in names, numbers and dates, and adds one for each option
of PostHog's schema. `seen` says in how many files a form was found, `origin` where it is from.

Two tests use the list:

- `crates/api/tests/insights/stored.rs` converts each insight, saves it on the whole server,
  opens it, calculates it, and shows it on a dashboard with a date range and a filter.
  `STORED_INSIGHTS_ONLY=funnels,trends-0a` runs a part, and `STORED_INSIGHTS_REPORT=<file>`
  writes what became of each.
- `web/src/features/insights/stored.test.tsx` opens the queries in the editor.

`fixtures/insights/stored-refused.json` has those that do not work with their message. The tests
fail when one more is refused, and also when one of them works, so that the file stays true.
`docs/compat/insights.md` sums it up.
