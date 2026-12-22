# 10. What is not migrated, gaps and open points

## 10.1 Not possible for technical reasons

| What | Reason | Tell the user |
| --- | --- | --- |
| Web sessions, remember-me cookies, password reset links | Signed with the old key | Everybody signs in again |
| Passkeys, if the host name changes | Bound to the host name | List of users, ask them to add a new one |
| OAuth and SSO logins, if the application or redirect address changes | Kept by the provider | List of users with no other method |
| OAuth access tokens and connected apps | Out of scope | Connect again |
| Plaintext of API keys | Only hashes exist | Keys go on working through the hash |
| Values encrypted with a lost key | | List of table, column, id |
| Recordings past their retention, with missing blocks, or v1 without files | Not in storage | Count per month |
| AI prompts and answers past 30 days, logs and traces past 14 | TTL | Dates |
| One event sent directly to both sides around midnight UTC | It can have another day on each side, so another key | Number of pairs. PostHog counts both too |
| Events sent directly to both sides without a uuid | Nothing links the two | Known limit, cannot be counted |
| Cookieless visitors across the switch | Daily salts | Unique visitors of that one day count double |
| Person properties at the time of old events, where never stored | Before person-on-events | Joined values from now |

## 10.2 Outside v1: report with counts

`check` prints for each a count of live rows and the last change. Nothing here is dropped in silence.

- v2: error tracking ([08](08-other-products.md)).
- v3: AI, logs, traces; metrics later.
- Experiments (`posthog_experiment` and related), surveys (`posthog_survey`; answers are `survey sent` events and are copied), early access features.
- Hog functions, workflows (`posthog_hogflow`), plugins, transformations. **Transformations change events at intake** (GeoIP, user agent, drop filters). An active custom one means that new events will look different: warn.
- Batch exports, data warehouse sources, saved queries and materialised views (`posthog_datawarehousesavedquery`, `posthog_externaldatasource`). **SQL insights that use them break**: list those insights.
- Subscriptions, alerts, exported assets (`posthog_exportedasset`), session playlists, heatmaps (`sharded_heatmaps`), saved heatmaps, toolbars, web analytics filters, product tours, support conversations, customer analytics, managed proxies, change requests (approvals), activity log (`posthog_activitylog`: an audit trail that some users must keep. Offer an export to a file).
- Insights and dashboards with unsupported kinds or widgets: the JSON is kept, shown as "not supported".

## 10.3 Gaps because `ee/` is absent

| Gap | What we know from outside | How `check` settles it |
| --- | --- | --- |
| Column history of `ee_role`, `ee_rolemembership`, `ee_accesscontrol`, `ee_organizationresourceaccess`, `ee_scim*` | HEAD models are now in `products/access_control/backend/models/`, still with the `ee` label | `information_schema` and `django_migrations` where `app = 'ee'` |
| `ee_explicitteammembership`, `ee_dashboardprivilege`, `ee_featureflagroleaccess`, `ee_license` | Only names, in migrations and helpers such as `posthog/rbac/migrations/` | Same. If rows exist in the first three: stop and show them |
| `ee_enterpriseeventdefinition`, `ee_enterprisepropertydefinition` | Link columns and names of what was copied out (1.8) | Same |
| Creation of materialised columns | Naming and comments (3.2) | `system.columns`. Not needed for the copy |
| Google and SAML login backends: format of `uid` | Table and settings names | Look at the shape of `uid` per provider, without printing it |
| Clickhouse helpers for recordings in `ee/` (old LTS code) | Table columns | Decode a sample |

## 10.4 UNVERIFIED

| Statement | Where | Test |
| --- | --- | --- |
| Formats v1, LTS, `session_recording_events` | 5.4, 5.5 | Decode samples. The fixtures show what we expect |
| Early v2 keys without retention folder | 5.3 | Pattern of keys in the listing |
| Conversion table of legacy insight filters | 6.3 | Compare with insights that have both fields |
| Which code last read the flag column `rollout_percentage` | 6.7 | Count flags where it matters |
| Django iteration counts per release | 4.4 | Not needed: read from the string |
| Whether numbers in log and span attributes survived on ClickHouse versions before 26.3 | 8.3 | Share of empty values per key |
| Store periods 1 to 3 | 5.6 | Endpoints in the environment of the containers, dates of the objects in each store |
| A person delete whose override was replaced by a newer one | 1.9 | Count events where it could matter |
| Our `$mirrored_by` survives at the old side | 7.4 | Send one test event before the switch and read it back. The code has no step that removes it, apart from custom transformations |
| Overrides are never squashed, and events of deleted persons are never removed, on self-hosted | 3.5, 3.7 | Oldest row in each table |
| `posthog_asyncmigration.status = 2` means completed | 2.1 | Print |
| Behaviour of a fork | everywhere | The rules in 2.2 |

## 10.5 Decisions for the user or the orchestrator

1. Does the target have environments in v1 (several teams in one project)?
2. Does the target do access control per resource? If not, what happens to users whose access would grow?
3. Person properties: current value (the default at a self-hosted source) or value at the time of the event?
4. Keep AI content beyond 30 days by an early archive?
5. Run v1 with logs, traces and AI still going to the old instance, or wait for v3?
