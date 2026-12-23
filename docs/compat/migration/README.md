# Migrating from a self-hosted PostHog

What the CLI (`migrate check | mirror | copy | verify | cutover`) must know about the source. Written from the code of PostHog at commit 91bf421c (December 2026), without its `ee/` folder, and without access to any running instance. Things that code could not prove are marked **UNVERIFIED**, with the way `check` can settle them (all in [10](10-out-of-scope-and-gaps.md)).

| Page | Content |
| --- | --- |
| [01 Postgres inventory](01-postgres-inventory.md) | Databases, tables, keys, soft deletes, paging |
| [02 Versions and check](02-versions-and-check.md) | How to detect what a source can do, supported range, checklist, load limits |
| [03 ClickHouse](03-clickhouse.md) | Events, persons, streaming, late events, counting |
| [04 Secrets and sign-in](04-secrets-and-auth.md) | Encryption, passwords, API keys, 2FA, passkeys, SSO, sessions |
| [05 Recordings](05-recordings.md) | Each storage format, two object stores |
| [06 Query and filter formats](06-query-and-filter-formats.md) | Insights, dashboards, cohorts, flags, actions |
| [07 Mirror and cutover](07-mirror-and-cutover.md) | Forwarding events, overlap, order of steps |
| [08 Other products](08-other-products.md) | AI, logs, traces, metrics, error tracking |
| [09 Rollback](09-rollback.md) | What the old instance would lack |
| [10 Out of scope and gaps](10-out-of-scope-and-gaps.md) | Not migrated, `ee/` gaps, open points, decisions |
| [Appendix: Postgres columns](appendix-postgres-columns.md), [as JSON](postgres-columns.json) | Each column with type and the migration that added it |

Synthetic samples and a verify script: [fixtures/migration](../../../fixtures/migration/README.md).

## Ten things to know first

1. **A stored `person_id` in events is not the final one.** Merges are in `person_distinct_id_overrides`. Load them before the first page and again after the last one, and apply them to all copied events ([3.5](03-clickhouse.md)). That nothing writes them back on self-hosted installs is **UNVERIFIED**: the hobby compose file has no service for that job.
2. **Events of deleted people are likely still in ClickHouse** (**UNVERIFIED**, for the same reason). Read the open deletes first and skip those events, but only up to the time of the delete: the same person uuid is used again when the person returns ([1.9](01-postgres-inventory.md)).
3. **uuid alone is not the key of an event.** The key is (team, UTC day, event name, distinct id, uuid). Count and deduplicate by it ([3.4](03-clickhouse.md)).
4. **When forwarding, leave out `sent_at`** and send our corrected `timestamp`, our `uuid`, a non-empty `$ip` as a property, and a marker. Otherwise times move by the delay in the queue, all visitors get our server's address, and the copy cannot recognise our own events ([7.2](07-mirror-and-cutover.md), [7.4](07-mirror-and-cutover.md)).
5. **Recording blocks do not name their server.** With MinIO and SeaweedFS both in use, look each block up in both. The old interface cannot show the ones left in MinIO, but we can still read them ([5.6](05-recordings.md)).
6. **Insights with only `filters` may exist and are blank at the source too.** PostHog removed its converter, so we need our own ([6.1](06-query-and-filter-formats.md)).
7. **Static cohort members are in two places.** Take the union ([1.5](01-postgres-inventory.md)).
8. **There are two encryption schemes and five kinds of API key hash.** Values can be encrypted several times over ([04](04-secrets-and-auth.md)).
9. **AI prompts and answers are only in `ai_events` and expire after 30 days. Logs and traces expire after 14.** The copy of the events brings the texts that are still there. For logs and traces, sending to both sides for one retention period replaces a copy ([8.1](08-other-products.md)).
10. **Person filters use today's properties at a self-hosted source by default**, not those at the time of the event. Other results at the target are then not lost data ([3.5](03-clickhouse.md)).

## Every entity

Methods: **SQL** is a direct copy with keyset paging. **CH** is streamed from ClickHouse. **Objects** is from object storage. Target: *v1*, *v2*, *v3*, *report* (count it and tell the user).

| Entity | Source | Target | Method | Risk |
| --- | --- | --- | --- | --- |
| Organisations | `posthog_organization` | v1 | SQL by id | Low |
| Projects | `posthog_project` | v1 | SQL by id | Missing before 0396 |
| Environments (teams) | `posthog_team` | v1 | SQL by id | High: several per project |
| Project tokens | `posthog_team.api_token` | v1 | Byte for byte | High: every SDK depends on it |
| Secret and rotated project tokens | `posthog_projectsecretapikey`, `posthog_team.secret_api_token*`, `posthog_revokedteamsecrettoken` | v1 | Hash with sha256 | Three places |
| Users | `posthog_user` | v1 | SQL, hash as is | Double e-mails by case |
| Memberships, invites | `posthog_organizationmembership`, `...invite` | v1 | SQL | Low |
| Access levels, roles | `ee_accesscontrol`, `ee_role`, `ee_rolemembership`, older tables | v1 if supported, else stop | SQL | High: access could widen |
| Property access rules | `access_control_propertyaccesscontrol` | Report, stop if used | | High |
| 2FA, backup codes | `otp_totp_totpdevice`, `otp_static_*` | v1 | SQL | Third-party tables |
| Passkeys | `posthog_webauthncredential` | v1 | SQL | Only with the same host name |
| Social logins, SSO | `social_auth_usersocialauth`, `posthog_organizationdomain`, `posthog_identityproviderconfig` | v1 in part | SQL | Users locked out |
| Sessions | `django_session` | No | | Everyone signs in again |
| Personal API keys | `posthog_personalapikey` | v1 | Hash as is | Four hash forms |
| Persons | `posthog_person` | v1 | SQL by (team, id), then delta | Tombstones, late flush |
| Distinct ids | `posthog_persondistinctid` | v1 | SQL by id | Tombstones |
| Personless ids | `posthog_personlessdistinctid` | v1 | SQL | Forgotten easily |
| Person overrides | CH `person_distinct_id_overrides`, older tables | v1 | CH, applied to events | High |
| Groups, group types | `posthog_group`, `posthog_grouptypemapping` | v1 | SQL | Types by project, before events |
| Dynamic cohorts | `posthog_cohort` | v1 | SQL, convert, compute again | Old formats |
| Static cohorts | CH `person_static_cohort` and `posthog_cohortpeople` | v1 | Union | Members missing in one |
| Feature flags | `posthog_featureflag` | v1 | SQL, convert | High: hash must be equal |
| Hash key overrides | `posthog_featureflaghashkeyoverride` | v1 | SQL, twice | Variant changes |
| Encrypted flag payloads | `filters.payloads` | v1 | Decrypt, encrypt again | Own key scheme |
| Evaluation contexts, scheduled changes | `posthog_evaluationcontext` ..., `posthog_scheduledchange` | v1 or report | SQL | Change fires at only one side |
| Dashboards, tiles, text cards | `posthog_dashboard`, `..tile`, `posthog_text` | v1 | SQL | `deleted` can be null |
| Insights | `posthog_dashboarditem` | v1 | SQL, upgrade | `filters` only, other kinds |
| SQL variables | `posthog_insightvariable` | v1 | SQL | Low |
| Sharing links | `posthog_sharingconfiguration`, `posthog_sharepassword` | v1 or report | SQL | Public links break |
| Events | CH `sharded_events` | v1 | CH by team and day | High: main part of the work |
| `$ai_*` content | CH `ai_events`, bucket `ai-blobs` | v3 | CH and Objects | Expires after 30 days |
| Event and property definitions | `posthog_eventdefinition`, `posthog_propertydefinition`, metadata tables, `ee_enterprise*` | v1 | SQL | Descriptions elsewhere |
| Actions | `posthog_action`, `posthog_actionstep` | v1 | SQL | Old steps |
| Annotations | `posthog_annotation` | v1 or report | SQL | Low |
| Notebooks, comments, tags | `posthog_notebook`, `posthog_comment`, `posthog_tag`, `posthog_taggeditem` | v1 or report | SQL | Embedded queries |
| Uploaded media | `posthog_uploadedmedia`, prefix `media_uploads/` | v1 | SQL and Objects | Links in text cards |
| Recordings | CH `session_replay_events`, blocks | v1 | CH and Objects | High: two stores, five formats |
| Playlists, pinned recordings | `posthog_sessionrecordingplaylist`, `..item`, `posthog_sessionrecording` | v1 or report | SQL | Pins protect from expiry |
| Console logs of recordings | CH `log_entries` | v1 or report | CH | 90 days |
| Heatmaps | CH `sharded_heatmaps` | Report | | Not in events |
| Open deletes | `posthog_asyncdeletion`, `posthog_datadeletionrequest`, CH `adhoc_events_deletion` | v1 | Read first and again at the end | High: erased data returns, or too much is left out |
| Error tracking | `posthog_errortracking*`, `symbolsets/` | v2 | SQL and Objects | Issue ids by override |
| Logs | CH `logs34`, `logs32` | v3 | Send to both, or CH | 14 days, no key |
| Traces | CH `trace_spans` | v3 | Send to both, or CH | 14 days |
| Metrics | CH `metrics4_*` | Report | | |
| Experiments, surveys, CDP, exports, warehouse, alerts, subscriptions, audit log | See [10.2](10-out-of-scope-and-gaps.md) | Report | | Stop working when the old instance goes |
