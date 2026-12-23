# 9. Rollback

Going back means: clients talk to the old instance again. The old one was only read by us, plus what the mirror sent through its public intake.

What an operator does is in [docs/migration.md](../../migration.md#going-back-to-the-old-instance). Built: `migrate rollback` with `--start`, `--send-events` and `--list`, the hashes of deleted distinct ids for 30 days after the cutover, and the rules for a second move. Numbers of a rehearsal with clients are in 9.5.

## 9.1 What the old instance would lack

| Data created after cutover | Mirror still on | Mirror off |
| --- | --- | --- |
| Events | Complete, up to the queue. Send the rest before switching | **Missing from cutover on.** Can be sent later from our store with the original uuid and time: `/batch/` accepts old times |
| Persons, merges, group properties | Rebuilt from the events | Rebuilt when the events are sent later, in order. Merges then run late, so events between can have other person ids until overrides apply |
| Recordings | Complete except for dropped chunks | Missing. Sending later does not work well: messages older than 7 days are dropped, and the index uses arrival rules. Keep them here for viewing |
| Dashboards, insights, cohorts, flags, annotations, actions, saved SQL | **Missing** | **Missing** |
| Flag changes | Missing: users would get old flag states. The most dangerous point | Same |
| Flag hash key overrides from `/flags` | Missing: some users change variant | Same |
| Users, invites, new passwords, new API keys, 2FA changes | Missing. New keys stop working. **Deactivated users and revoked keys are active again** | Same |
| Static cohort members added | Missing | Missing |
| Definitions | Made again from events. Descriptions and tags missing | Missing |
| Deletes (persons, events, recordings) | **Not done there: deleted data comes back** | Same |
| Logs, traces, AI | Complete if forwarded (8.6) | Logs and traces older than 24 hours get the time of arrival, so they cannot be sent later |
| Webhooks, destinations, alerts, exports | **Were sent by the old one the whole time**, if it was left on | Not sent |

## 9.2 Making rollback possible

1. Keep the mirror on for a fixed time after cutover (two weeks is enough for a decision, and equals the retention of logs). Nothing in the old databases may be changed by hand during that time.
2. Write a **change journal** at the new instance from cutover: security changes (disabled users, revoked keys, role changes), deletes, flag changes. The rollback report lists them, so an operator can apply them at the old side. Do security changes and deletes first, before clients go back.
3. New API keys and project tokens made after cutover do not exist at the old side: list them.
4. Do not reuse ids that the old side could give out. If ids of insights or flags go on from the copied maximum on both sides, the same number means two things. Leave a gap: start new ids at the target 1,000,000 higher.
5. Test the rollback once before cutover: stop the mirror, switch one test project back and look.

## 9.3 Outgoing actions while both run

The mirrored events trigger webhooks, CDP destinations, batch exports, surveys, alerts and e-mail subscriptions at the old instance exactly as before. That is right as long as the new one does not send them. Turn on each one at only one side. `check` lists active ones: `posthog_hogfunction` (enabled, not deleted), `posthog_hogflow`, `posthog_batchexport`, `posthog_subscription`, `posthog_alertconfiguration`, `posthog_action` with `post_to_slack`, `posthog_pluginconfig`. All are outside v1, so they **stop at the moment the old instance is turned off**. Users must know that before cutover.

## 9.4 Point of no return

Going back is easy while the mirror is on and the old host is up. With the mirror off, `rollback` still lists what is only here and can send the events, but recordings stay here. `rollback` without `--start` and `--send-events` can be run at any time and changes nothing. The way back ends when the old host is switched off. `migrate close` then ends the move and removes the hashes of deleted people.

## 9.5 Rehearsed with clients

The step `back` of `crates/api/tests/whole_move.rs`, December 2026: against a real PostHog, and as a dry run with a small stand-in for it. Clients send in the form of posthog-js and posthog-node, with their retries, about 25 events a second and one recording without a break, to one address that is switched: old, new, old.

| | Real PostHog | Dry run |
| --- | --- | --- |
| How the address was switched | With a gap of 0.5 s and of 1.5 s | Both servers answered for 5 s |
| Failed requests by the switches | 31, all 502 | **0** |
| Events that a client gave up | 15 | 0 by the switches, 15 in a pause of 1.5 s made on purpose afterwards |
| Events there and back, with the mirror | 1,269 accepted, 1,269 at the old instance, 0 missing, 0 doubled | 1,408 of 1,408, 0 doubled |
| Snapshots of the recording | 103 of 103 | 115 of 115 |
| Without the mirror, by `--send-events` | 40 of 40 | 40 of 40 |
| Here after the next copy | 1,264 of 1,264. The 5 of a person who was deleted here stay away | 1,403 of 1,403, and the same 5 |

The gap came only from the proxy of the test: neither the cutover nor the rollback stops a server. posthog-node tries four times within 0.7 s and then drops the events, so a gap that is longer loses them for good.

`cutover --finish` waits only for events that were forwarded before it began. Before December 2026 it waited for all of them, so with steady traffic it did not end.
