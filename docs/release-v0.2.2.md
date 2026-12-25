# v0.2.2

The part of the server.

## The update

It has three migrations. `0075` and `0076` of Postgres only add columns, and are done at once. `0015` of ClickHouse adds columns to `sessions` and changes its view, without a rewrite of anything: 15 ms with 12 million events, 33 ms with 30 million. The server is ready after about a second.

Afterwards a job goes through the events of all days once and adds the counts of page views, clicks, screens and URLs to the sessions, and then merges the table month by month. Until it is done, lists of sessions that sort or filter by these are up to twice as slow as in v0.2.1, and have the right numbers. The log says `all sessions have their counts` at the end. In this time merges and deletions of persons wait. If the server stops, the job begins again and nothing is counted twice.

The way back is a restore of the backup from right before the update, as for v0.2.0: v0.2.1 refuses to start on a database of a newer version. See [there](release-v0.2.0.md#the-way-back-to-v011) for what is lost, also with `--keep-log`.

## Measured

On VMs with 2 CPUs and 4 GB for everything and 2 GB for ClickHouse, with events coming in the whole time, a day of 0.6 to 1.2 million events and a session of 100,000 page views (`tests/load/counts.ts`):

| | 12.7 million events | 30.7 million events |
|---|---|---|
| Migration 0015, longest statement | 15 to 85 ms | 33 ms |
| Until all sessions have their counts | 1.5 minutes; 4.7 on a slower VM, with the merges | 4.2 minutes, and 21 s for the merges |
| Most memory of ClickHouse in this time | 509 MB | 738 MB |
| Most memory of one insert into `sessions` | 216 MB | 268 MB |
| Sessions compared with their events, wrong | 1,050,390, none | 2,550,769, none |
| Events that were accepted and are missing | none of 174,900 | none of 345,300 |

With 30.7 million events the merges were made by hand, right after a run without them. With 12.7 million the job made them.

Lists of 30 days in seconds, the second time each, for 12.7 million events on the slower VM:

| List | v0.2.1 | while the job works | afterwards |
|---|---|---|---|
| Newest | 1.5 | | 1.0 |
| By page views | 14.7 | 20 to 29 | 4.9 |
| By clicks | 17.3 | 21 to 22 | 3.8 |
| More than 6 page views | 6.8 | 9 to 11 | 1.3 |
| Filter on events and persons | 9.7 | 7.6 | 2.1 |
| The same, page 50 | 8.9 | 22.8 | 6.7 |
| Filter that few sessions meet, first page | 7.9 | | 6.3 |
| Filter that few sessions meet, page 6 | 6.3 | | 5.3 |

Without the merges, each session that was there before had two rows for good, and with 30.7 million events some lists took up to twice as long as in v0.2.1.

## How the counts stay right

A session does not hold numbers but sets of hashes: one for each event of a kind, made from what `events` keeps one row of (day, distinct id, uuid; the name is the set). The count is the size of the set. So an event that comes late, twice, or in another batch gives the same set, in any order. Deletions, merges and moves mark the session, and it is made again from its events, as before. While something is marked, queries read the events.

What it costs: 8 bytes for each page view, click and screen, which hardly compress.

## Known limits

- An event that is sent again with another URL leaves both URLs in the set until the daily check, which looks at the last 3 days. If the event is older than that, both stay. The same for one that is sent again with another session: the old session keeps it.
- Sorted by a count or the length and with filters on events and persons together, all events of the range are still read.
- A session with very many events has a large set, as it already has a large list of pages.

## Also new

- A session is in lists with a range of dates also if its id is no UUID but has a 7 at place 15. Such an id counted as one with a time in it, and the session was missing. This was so before v0.2.2.
- The program says its real version. It is in `Cargo.toml`, `Cargo.lock` and `web/openapi.json`, and `tools/release --push` refuses a tag that differs.
- Errors are never kept by a cache, also not a 404 for a file of the web app during an update.
- Pictures, styles and frames in a recorded page cannot read this server as the person who watches.
- Keys of a project have an end, and say who made them and when they were renewed. Recordings can be filtered by mouse activity. Destinations have other contents for some events, and "until N events". AI tools have the order of their calls. The pages for these are not part of this: see [ux/status/next.md](ux/status/next.md).
