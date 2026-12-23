# 7. Mirror, copy, cut-off and cutover

Mirror mode: clients send to the new instance, which stores each event and also forwards a copy to the old one. The old one stays complete, so we can compare both and go back.

## 7.1 How the old instance handles an event

1. `capture` (`rust/capture/src/events/analytics.rs`) takes `uuid` from the event if it is a valid UUID, otherwise **makes its own**. An empty string counts as missing; other bad values make the whole request fail.
2. Time (`rust/common/types/src/timestamp.rs`), first match wins:
   - `offset` (ms) present: `now - offset`.
   - `timestamp` and `sent_at` present, and property `$ignore_sent_at` is not true: `timestamp - (sent_at - now)`.
   - only `timestamp`: as given.
   - neither, or not readable: `now`.
   - Then: more than 23 hours in the future becomes `now`. A year outside 0 to 9999 becomes 1970-01-01.
   - `sent_at` comes from the body, **or from the query parameter `_`**.
   - Ingestion then cuts the time to milliseconds (`parseDate` in `nodejs/src/ingestion/common/timestamps.ts`), and ClickHouse limits it to 1900 to 2299.
3. IP: from `X-Forwarded-For` (first entry), `X-Real-IP` and similar headers, else the socket. A property `$ip` is kept only if it is **not empty**: when it is missing, null or `""`, the address of the sender is filled in (`sanitizeEvent` in `nodejs/src/common/utils/event.ts`). With `anonymize_ips` the property is deleted later, after GeoIP used it (`prepare-event-step.ts`). If the property `capture_internal` is present, the address of the sender counts as `127.0.0.1`.
4. Ingestion: GeoIP and other transformations (they add `$geoip_*`), cookieless handling, `$set`, `$set_once`, `$unset`, merges, groups, `drop_events_older_than`, then ClickHouse.
5. Deduplication:
   - In ClickHouse, at merge time, by (team_id, day, event, distinct_id, uuid), with these parts as they are **after** step 4: cookieless handling replaces the distinct id (`cookieless-manager.ts`), a custom transformation can change event name and distinct id (`hog-transformer.service.ts`), and the event name is cut at 200 UTF-16 units (`sanitizeEventName` in `nodejs/src/common/utils/db/utils.ts`). **This is the only one an install from the hobby compose file has.** A separate `kafka-deduplicator` service exists in `rust/` and is not in that file.
   - Persons are not protected by it: the same event twice applies `$set` twice, which gives the same result unless something else changed in between. A merge uses the event uuid as operation id, so it runs once.
   - Webhooks, CDP destinations, billing counts and real-time cohorts see both copies.

## 7.2 What to send

Send the event **after** the new instance fixed uuid and time, not the raw body:

```http
POST /batch/  HTTP/1.1
Content-Type: application/json
Content-Encoding: gzip

{"api_key": "<same project token>",
 "batch": [{"event": "...", "uuid": "<uuid stored by us>", "distinct_id": "...",
            "timestamp": "<time stored by us, UTC, microseconds>",
            "properties": {..., "$ip": "<client ip>", "$mirrored_by": "<id of this migration>"}, "$set": {...}, "$set_once": {...}}]}
```

| Point | Rule | Why |
| --- | --- | --- |
| `uuid` | Always set, the one we stored | Clients that send none would get two different ids |
| `$mirrored_by` | Always set, to a random id made for this migration. Replace a value that the client sent | The copy recognises our own events by it, also when their key changed (7.4) |
| `sent_at`, `offset`, query parameter `_` | **Leave out** | The correction uses the time of arrival at the old instance. With `sent_at` in place, each second that the event waits in our queue moves its time one second later |
| `timestamp` | Our corrected time | With no `sent_at` it is stored as given, cut to milliseconds |
| Future times | Send our clamped value | |
| `$sent_at` property | Add it if the client sent `sent_at` | The old instance sets it only from the field |
| `$ip` | Never send it missing, null or empty. If the client gave none, or null, send the client address. If our side does not store the address of this event, send `"$ip": "0.0.0.0"` and `"$geoip_disable": true`. Not `127.0.0.1` and not `capture_internal`: the GeoIP template replaces a loopback address with a fixed public one (`nodejs/src/cdp/templates/_transformations/geoip/geoip.template.ts`), and all these visitors would appear in one Swedish city. Never add a header only | The hobby proxy (Caddy, no `trusted_proxies` in `docker-compose.base.yml`) replaces `X-Forwarded-For` with the address of our server. All events would get the location of our server. **`$ip: null` does not mean "no address" to PostHog**: it stores the sender in its place, which would be our server |
| Project with `anonymize_ips` | Send the client address. Keep the setting equal on both sides, and set it on the old side first | The old instance uses the address for GeoIP and for cookieless ids, then deletes it. A cookieless event without an address is dropped |
| Event name | Send it whole. Cut it at 200 UTF-16 units (not bytes, not characters) in our own intake | Then the key is the same on both sides |
| `$geoip_disable` and other control properties | Pass as they are | |
| Token | The same project token | Tokens are copied, so each side finds its own project |
| Properties | As the client sent them, **before** our own additions (GeoIP, user agent, UTM) | The old one adds its own |
| `historical_migration` | Do not set | It sends the event down another path (separate topic, no real-time work) |
| `$snapshot` | Use `/s/`, see 7.5 | |
| Size | Up to 20 MB per request at `/batch`, 1 MB per event by default | Split |
| Response | 200 means accepted. 4xx (except 408, 429): do not retry the batch, find the bad event by splitting it in half. 5xx, 429, time out: retry with the same uuids | |

**Where to send.** To the address of the old instance as clients used it, or to the `capture` container directly. After DNS has moved, the old host name points to us: use an internal name, or an entry in the hosts file, or we loop. Add a header like `X-Mirrored-By` and refuse incoming requests that carry it.

**Order.** The old instance keys its queue by `token:distinct_id` and expects events of one user in order. Keep one queue per hash of (token, distinct_id), with one request at a time each. In a batch keep the order. An `$identify` that overtakes the events before it can create other persons.

**Never let the mirror slow down or stop intake.** Store first, then forward from a durable queue with an offset. If the old instance is down, the queue grows on disk. Show its age. When its limit is reached, drop the mirror, not the intake, and write down the range that was not sent, so it can be sent later. Late sending is safe for events (rules above), except where `drop_events_older_than` is set at the old side.

**Do not mirror `/flags`, `/decide`, surveys, remote config.** But see 7.6 on hash key overrides.

## 7.3 Persons and merges on both sides

The person uuid of a new person is **not random**: `UUIDv5(namespace 932979b4-65c3-4424-8467-0b66ec27bc22, "<team_id>:<distinct_id>")` (`nodejs/src/ingestion/common/persons/person-uuid.ts`), where the distinct id is the first one seen. If the new instance uses the same formula and the same team ids, new persons get the same uuid on both sides. That makes comparing possible, and a rollback clean. Test vectors are in the fixtures.

Older persons can have random uuids (before that formula), so copied persons keep the stored uuid.

Differences that still appear:

| Risk | Effect | What to do |
| --- | --- | --- |
| The first id is chosen by arrival: `$identify` creates the person from the target or from the anonymous id, depending on what exists | Other uuid | Compare the **grouping of distinct ids**, not uuids: same sets on both sides |
| Persons copied while events flow: the new side sees an event of a user it does not have yet, and makes a new person | Two persons for one user | Copy persons **before** the switch, then a delta after it. When a copied distinct id meets a new person: same uuid is fine, else merge the new person into the copied one, keep the older `created_at`, and write overrides for events already stored |
| `$set` on both sides in another order | Other property value | The old side has the later value of its own time order. Compare after the queue is empty, and report differences only for properties not changed in the last hour |
| Copy writes an older `properties` over a newer one | Lost update | Merge by key: for persons that exist, only add missing keys and take the smaller `created_at`. `$set_once` and `$initial_*` values of the **old** side win, since they are earlier |
| Merge refused because the source is already identified | Same rule on both sides needed | `$identify` and `$create_alias` do not merge a person with `is_identified = true`; `$merge_dangerously` does. The target must have the same rule and the same list of forbidden ids (`anonymous`, `null`, `undefined`, `0`, ... in `nodejs/src/common/persons/person-utils.ts`) |
| Person deleted on one side | Comes back on the other | Send deletes to both, or freeze deletes until cutover |
| Cookieless events | Distinct id and session id are made from a daily salt in Redis | Never equal on both sides. Exclude them from comparison by person. Copying the salts is not needed |

## 7.4 Overlap of history and mirrored events

Definitions: `M` is the moment when the first event is taken by the new instance and forwarded. `C` is the cut-off for the copy, after `M`.

1. **Before M:** `check`. Copy organisations, projects, tokens, users, keys, persons, distinct ids, groups, cohorts, flags, hash key overrides, dashboards. Start copying event months that are closed.
2. **M: switch the clients** (DNS or proxy). From now on the new instance gets everything, and the old one gets it from us, with our uuid. During a DNS change some clients still send directly to the old one for hours or days. Those events are only there.
3. **C: when the old instance receives nothing except from us.** Check this at its proxy log, or in the data: look for events with `inserted_at` after a time that we never sent.
4. Wait until our mirror queue is empty and the old consumers have no lag. Then run the last pass: all days with rows since the watermark (3.4), with **no upper limit** on `inserted_at` and no limit on `timestamp`. Do not stop at C: an event that a client sent before C can sit in the queue of the old instance and get an `inserted_at` after C. What arrived after C from us is skipped by its marker.
5. Load overrides and deletes again and apply them to all copied rows (3.5, 1.9).
6. `migrate cutover --finish` does steps 4 and 5 once more. A recording is copied when our own part of it is here, or 15 minutes (`MIGRATE_RECENT_MINUTES`) after the source has stored its last block, when no part can be on its way any more. Until then the copy is repeated every 2 minutes (`MIGRATE_WAIT_SECONDS`), and so are the copy and the comparison of the events for at most 30 minutes while some of the latest ones are not here yet. Recordings that began after the command need no copy. It can be interrupted and started again.
   The recordings are compared after each of these copies as well.
7. Then stop the mirror, or keep it (see [09](09-rollback.md)).

**Why this has no gap and no double.** Every event in the old instance came either directly from a client (then only the copy brings it) or from us (then it has our uuid). For the second kind the copy must do nothing. The key (team, day, event, distinct_id, uuid) alone does not ensure that, because the old instance can change event name and distinct id (7.1, step 5). So:

| Row at the source | At our side | Copy |
| --- | --- | --- |
| `$mirrored_by` is our id | A live row (`version > 0`) with the same team, `toDate(timestamp)` and uuid | Skip |
| `$mirrored_by` is our id | No such row | **Do not insert it. Report it**, and let `verify` fail until an operator decides. Our side lost the event, or a user deleted it here |
| Another marker, or none | | Copy with version 0. If a live row has the same key, that one wins |

- Read the marker with `JSONExtractString(properties, '$mirrored_by')`. Look the uuids up in one query per page. The target has an index on `uuid`.
- The marker is an ordinary property. Cookieless handling and the built-in steps keep it. A custom transformation that builds new properties removes it; only properties that start with `$ai_gateway` are protected, and those are not for us. Then the event looks like a direct one and can be doubled if its key changed too. `check` warns about active custom transformations. After the copy, list uuids that have a live and a copied row on the same day with another event name or distinct id.
- A transformation can also drop an event at the old side. That is no loss at ours.
- Show the marker nowhere in our own interface, and take it out if events are ever copied back.

Conditions:

- The target deduplicates by exactly this key, also across months and long after the first insert, not only within a short window.
- **The live row wins** over the copied one: live rows have the ingestion time in microseconds as version, copied rows 0. The copied row went through other transformations and has another person id. What this means for copying a day twice is in 3.4.
- The day must be equal on both sides, so `timestamp` must be sent as stored, and both must clamp in the same way before it is sent. The cut to milliseconds never changes the day.
- Distinct ids are compared after cleaning: PostHog replaces `\u0000` with `\ufffd` (`sanitizeString`) and cuts long ids at 200 characters. Apply the same in the new intake, or the keys differ.
- Clients that **send directly to both** in the DNS phase and retry: without a client uuid these are two events. This cannot be found out afterwards. Rare: report it as a known limit.
- **An event that reached both sides directly around midnight UTC** can have the same uuid, but another day on each side, if its time comes from the arrival (no `timestamp`, or corrected with `sent_at`). Then both rows stay. The same happens inside PostHog when a client retries over midnight. Very rare, a known limit: count such pairs (same team, event, distinct id and uuid on two neighbouring days, one live and one copied) and report them. Do not delete them, since PostHog counts both as well.

Do not use a cut on `timestamp` ("copy all before M"). Events arrive late: mobile clients send days later, and such an event would be in neither part, or in both.

If there is no mirror at all: stop intake at the old side, copy, switch. Clients of posthog-js keep and resend events for a while, others lose them.

## 7.5 Recordings

- Forward `/s/` bodies. Each message has `$session_id`, `$window_id`, `$snapshot_data`, `$snapshot_source`, `distinct_id`, and the time of its events inside.
- **There is no deduplication of snapshots at the old side.** A retry after a time out stores the block twice. Prefer a lost chunk to a double: retry only when the connection failed before the body was sent, else once.
- The old side corrects clock skew in steps of 5 minutes from `sent_at` and arrival (`CLOCK_SKEW_QUANTUM_MS` in `nodejs/src/ingestion/pipelines/sessionreplay/parse-message-step.ts`), and messages far from now (7 days) are dropped. So send without long waits, and drop messages that waited longer than about 2 minutes, or correct the times ourselves and leave out `sent_at`.
- Overlap: sessions that were open at `M` have their first part only at the old side. For each session id that exists on both sides, copy only blocks whose events are before our own first event, compared per window. Then remove equal pairs (window, timestamp, event hash).
- All mirrored recordings double the storage at the old side only if it kept its own, which it does not: it stores each once. Disk use there goes on growing as before.

## 7.6 Things that change without an event

| Change | Where after M | Rule |
| --- | --- | --- |
| Flag hash key overrides | `/flags` at the new instance writes them | Copy once before M and again after C. On conflict keep the earlier row, which is the old one |
| Dashboards, insights, flags, cohorts edited by users | One side only | **Make the old interface read-only by agreement at the copy**, or repeat the copy of metadata right before cutover and refuse if both sides changed |
| `posthog_featureflag` changes in emergencies | Both | Give an operator command that applies one flag to both sides |
| Definitions (`eventdefinition`) | Both make their own | Merge by name |
| Group properties | `$groupidentify` is mirrored | Same rules as persons |

## 7.7 Order of the CLI steps

`check` → `copy --metadata --persons` → `copy --events --closed-months` → switch with `mirror` on → wait for C and for empty queues → `copy --delta` (days since the watermark, then overrides and deletes again) → `verify` → `cutover` (final metadata, last delta, stop, report). Every step can be repeated. Progress is kept at the target in a table with one row per unit (entity, team, day or cursor range), with the counts read, written, skipped with reason, and a checksum. The watermark of a pass is saved before its first page. A unit is done only when its rows and its state row are committed. If both cannot be in one transaction (ClickHouse rows, Postgres state), write rows first: repeating them is harmless.

## 7.8 How long it takes and what it needs

Measured in December 2026 with `tools/test/history-speed`: 6 million made-up events of about 2 KB (properties 1.7 KB, person 0.4 KB) over 364 days, 40 events of 8 MB on one day, 100 AI events of 24 MB on another, and 4,000 recordings. The old ClickHouse had 2 CPUs and 2 GB of memory, the new one the same, on a VM of 8 CPUs.

| | Default limit (15 MB/s) | No limit |
| --- | --- | --- |
| `copy --events` | 5,100 events per second | 7,700 to 8,600 events per second |
| CPU of the old / new ClickHouse | 0.3 / 0.7 cores | 0.3 / 1.2 cores |
| A question over 7 days at the old one, before: 105 ms | | 108 ms, 95% 155 ms |
| An insert of 1,000 events here, before: 120 ms, 95% 177 ms | | 128 ms, 95% 294 ms |

- **Time for the events:** their uncompressed size at the source, and a quarter more, divided by `MIGRATE_COPY_MB_PER_SECOND`. 1 million events of this size take about 3.3 minutes with the default and 2 without a limit, and then the new ClickHouse is what limits it. A slower machine needs up to twice as long.
- **`verify --events`:** 124 seconds for 6 million, so about 20 per million.
- **Large events**, such as AI events with long prompts: each one above 1 MB is stored and compared alone. That takes about half a second for each, in the copy and again in `verify`: 2,000 of 1 to 25 MB on one day took 17 minutes each time.
- **Recordings:** the size of their blocks divided by the same limit. 40 GB take about 45 minutes. `verify --recordings` takes about as long again.
- **Disk:** 0.4 KB per event of this kind, so 2.5 GB for 6 million. Parts that ClickHouse has merged stay for some minutes, and 7.1 GB were in use for a while, so leave 10 GB free beyond the result.
- **Memory:** the program needed up to 210 MB, and 312 MB for the day with 2,000 large events. ClickHouse here needed up to 550 MB for one insert, for an event of 25 MB, and up to 304 MB for a question of `verify`. The largest query at the source needed 620 MB. Hostile or very large data at the source can need more in the program: at most about 1 GB for a recording (512 MB unpacked, and what is read ahead), and 256 MB for an AI event with its files.
- **An old ClickHouse without free memory** refuses questions, for example while it merges large rows. The program waits and asks again, for up to a minute each time, and goes on. The copy can become ten times slower then. Nothing is lost.

These are measured, except for the 40 GB of recordings, which are calculated.
