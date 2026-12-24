# v0.2.2

The part of the server. Written on 2026-12-24, and not compiled or tested yet: that happens in the round.

## The update

It has three migrations. `0075` and `0076` of Postgres only add columns, and are done at once. `0015` of ClickHouse adds columns to `sessions` and changes its view, without a rewrite of anything.

Afterwards a job goes through the events of all days once and adds the counts of page views, clicks, screens and URLs to the sessions. Until it is done, lists of sessions that sort or filter by these are as slow as in v0.2.1, and have the right numbers. The log says `all sessions have their counts` at the end. In this time merges and deletions of persons wait. If the server stops, the job begins again and nothing is counted twice.

The way back is a restore of the backup from right before the update, as for v0.2.0: v0.2.1 refuses to start on a database of a newer version. See [there](release-v0.2.0.md#the-way-back-to-v011) for what is lost, also with `--keep-log`.

## How the counts stay right

A session does not hold numbers but sets of hashes: one for each event of a kind, made from what `events` keeps one row of (day, distinct id, uuid; the name is the set). The count is the size of the set. So an event that comes late, twice, or in another batch gives the same set, in any order. Deletions, merges and moves mark the session, and it is made again from its events, as before. While something is marked, queries read the events.

What it costs: 8 bytes for each page view, click and screen, which hardly compress.

## Known limits

- An event that is sent again with another URL leaves both URLs in the set until the daily check, which looks at the last 3 days. If the event is older than that, both stay. The same for one that is sent again with another session: the old session keeps it.
- Sorted by a count or the length and with filters on events and persons together, all events of the range are still read.
- A session with very many events has a large set, as it already has a large list of pages.

## Also new

- The program says its real version. It is in `Cargo.toml`, `Cargo.lock` and `web/openapi.json`, and `tools/release --push` refuses a tag that differs.
- Errors are never kept by a cache, also not a 404 for a file of the web app during an update.
- Pictures, styles and frames in a recorded page cannot read this server as the person who watches.
- Keys of a project have an end, and say who made them and when they were renewed. Recordings can be filtered by mouse activity. Destinations have other contents for some events, and "until N events". AI tools have the order of their calls. The pages for these are not part of this: see [ux/status/next.md](ux/status/next.md).
