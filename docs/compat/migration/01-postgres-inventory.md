# 1. Postgres inventory

Paths are relative to the PostHog checkout (commit 91bf421c). Exact columns, types and the migration that added each one are in [appendix-postgres-columns.md](appendix-postgres-columns.md) and, for tools, [postgres-columns.json](postgres-columns.json). This page holds what a column list cannot tell you.

## 1.1 Databases

| Database | Found through | Holds |
| --- | --- | --- |
| Main (`posthog`) | `DATABASE_URL`, or `POSTHOG_DB_NAME`, `POSTHOG_DB_USER`, `POSTHOG_DB_PASSWORD`, `POSTHOG_POSTGRES_HOST`, `POSTHOG_POSTGRES_PORT` | Everything not listed below |
| Persons | `PERSONS_DATABASE_URL` | person, distinct id, person override, flag hash key override, cohort member, group and group type mapping tables |
| Behavioural cohorts | `BEHAVIORAL_COHORTS_DATABASE_URL` | Realtime cohort state. Derived, do not copy |
| Cyclotron (`cyclotron_node`) | compose file | Job queue of the CDP. Do not copy |
| Product databases | `PRODUCT_DB_<NAME>_WRITER_URL` | stamphog, visual_review, warehouse_sources_queue, ui_customization. Outside v1 |

Sources: `posthog/settings/data_stores.py`, `posthog/person_db_router.py`, `products/db_routing.yaml`, `docker-compose.hobby.yml`.

- The hobby compose file sets `PERSONS_DATABASE_URL` to the **same** database as the main one. The base and development files use a separate `posthog_persons` database. `check` must take two connection strings, treat them as equal when only one is given, and look for `posthog_person` in both. If both have it, compare row counts and the newest `created_at`, and stop if it cannot tell which is live.
- `PERSON_TABLE_NAME` can rename the person table (default `posthog_person`). A 64-way hash-partitioned `posthog_person_new` can exist beside it. Look at `pg_class.relkind`: `p` is partitioned, `v` is a view.
- There are no foreign keys from person tables to the main database, so orphans are possible (rows for a deleted team, distinct ids with no person). Report and skip them, never fail on them.

### Person rows can lag at HEAD

With `PERSONHOG_WRITE_PATH='leader'` (hobby at HEAD) the newest person state lives in the personhog leader and its Kafka changelog. The writer flushes to Postgres about every 5 seconds. Before the last copy pass of persons:

1. Stop capture and wait until the ingestion and personhog consumer groups have no lag.
2. If the tables exist, require no row in `lifecycle_op` with `completed_at IS NULL`, and empty `person_publish_outbox`, `person_tombstone_publish_queue` and `person_pg_cleanup_queue`.
3. Wait at least two flush intervals.

## 1.2 Tenancy

| Entity | Table | Key | Notes |
| --- | --- | --- | --- |
| Organisation | `posthog_organization` | `id` uuid | `slug` is unique. `is_pending_deletion` means a delete is running: report, do not copy by default |
| Project | `posthog_project` | `id` bigint | Equal to the id of its root team. Added in 0396: older sources have none, and then each team is its own project |
| Environment | `posthog_team` | `id` int, `uuid` | `project_id`, and `parent_team_id` (0705) which is null on a root team. No soft delete |
| Membership | `posthog_organizationmembership` | uuid | `level` 1 member, 8 admin, 15 owner |
| Invite | `posthog_organizationinvite` | uuid, which is also the secret in the link | `private_project_access` jsonb holds `[{"id": team_id, "level": ...}]`. Expired after 3 days, so copy only live ones or just report them |
| Domain | `posthog_organizationdomain` | uuid | `verified_at`, `jit_provisioning_enabled`, `sso_enforcement`, `saml_*` |

**Environments.** One project can have several teams. Child environments share many objects with the root team, because models that use `RootTeamMixin` always save under the root team: cohorts, group type mappings (keyed by `project_id`), actions, insight variables and more. Events and persons belong to the exact `team_id`. So: keep `team_id` on events and persons as it is, resolve shared objects through `project_id`, and never assume that `team_id = project_id`. If the target has no environments in v1, `check` must list every project with more than one team and stop until the operator chooses.

**Tokens.** `posthog_team.api_token` is public and unique. New ones start with `phc_`, very old ones have no prefix. Copy byte for byte: every deployed SDK uses it. `secret_api_token` and `secret_api_token_backup` (0726) are plaintext secrets (`phs_`). HEAD moved them into `posthog_projectsecretapikey` as hashes and dropped them from the Django state in 1466, but the columns can still be there and filled. Read both places. `posthog_revokedteamsecrettoken` lists hashes that must stay rejected.

**Team settings that change results** and so must be copied or reported: `timezone`, `week_start_day`, `test_account_filters`, `path_cleaning_filters`, `person_display_name_properties`, `person_processing_opt_out`, `cookieless_server_hash_mode`, `anonymize_ips`, `modifiers` (can hold `personsOnEventsMode`), `drop_events_older_than`, `event_retention_months`, `session_recording_*`, `recording_domains`, `app_urls`, `data_attributes`, `primary_dashboard_id`, `extra_settings`.

## 1.3 Users and access

`posthog_user`: `id` int, `uuid`, `email` (unique as stored: check for pairs that differ only by case before you add a case-insensitive unique index), `password` varchar(128), `distinct_id`, `is_active`, `is_email_verified`, `pending_email`, `type` (`human` or `service_account`, 1455). Password formats are in [04](04-secrets-and-auth.md).

Access levels live in three layers. Apply the most recent one that has rows:

1. **`ee_accesscontrol`** (current; the model is outside `ee/` at HEAD, in `products/access_control/backend/models/`): `id` uuid, `team_id`, `resource` varchar(32), `resource_id` varchar(36) or null for the whole resource type, `access_level` varchar(32), and at most one of `organization_member_id` or `role_id`. Neither means the default for the project. Unique on (resource, resource_id, team, organization_member, role).
   - `resource = 'project'` with `resource_id = <team id>`: `none`, `member`, `admin`.
   - other resources: `none`, `viewer`, `editor`, `manager`.
2. **`ee_role`**, **`ee_rolemembership`** (`role_id`, `user_id`, `organization_member_id`). `ee_role.organization_access_level` is null or 8.
3. Older, may exist: **`ee_explicitteammembership`** (private projects) with `posthog_team.access_control = true`, **`ee_organizationresourceaccess`** (21 view, 37 edit), and `posthog_dashboard.restriction_level` (21 anyone can edit, 37 only listed people) with **`ee_dashboardprivilege`**.

`posthog_organization.uses_most_specific_access_resolution` (1341) changes how overlapping rules combine: false or null means the highest level wins, true means the most specific rule wins. `access_control_propertyaccesscontrol` can hide single event and person properties. If any row exists there, the target must support it or refuse to open that project to those users.

If the target has only organisation levels in v1, `check` must list each member whose access would become wider. Widening access silently is a security fault, so the safe default is to stop.

## 1.4 Persons, distinct ids, groups

| Table | Key | What to know |
| --- | --- | --- |
| `posthog_person` | `id` bigint; `uuid` per team | `is_deleted` (persons migration 20260727) marks tombstones: properties are cleared and `version` is raised. Filter them, but keep the uuid in the report. (team_id, uuid) can be duplicated on hobby installs |
| `posthog_persondistinctid` | (team_id, distinct_id) unique, tombstones included | `version` starts at 0 and rises on each reassignment. Also has `is_deleted` |
| `posthog_personlessdistinctid` | (team_id, distinct_id) | Distinct ids seen only on personless events, with `is_merged`. Needed: it decides whether a later identify emits an override for old personless events |
| `posthog_flatpersonoverride`, `posthog_personoverride`, `posthog_personoverridemapping`, `posthog_pendingpersonoverride` | | Legacy ways to map an old person to the merged one. See section 3.5 |
| `posthog_group` | (team_id, group_key, group_type_index) | `group_properties`, `version`, `created_at` |
| `posthog_grouptypemapping` | (project_id, group_type_index), index 0 to 4 | Must be copied before events, since events hold only `$group_0`... values |
| `posthog_cohortpeople` | `id` | Static members only. See 1.5 |
| `posthog_featureflaghashkeyoverride` | (team_id, person_id, feature_flag_key) | `hash_key` replaces the distinct id when a flag with `ensure_experience_continuity` is hashed. Losing it changes flag values for users who were bucketed before login |

Postgres is the truth for persons. ClickHouse `person` and `person_distinct_id2` are copies that can lag or hold leftovers (`posthog/management/commands/fix_orphaned_ch_persons.py`, `sync_persons_to_clickhouse.py` exist for that reason). Copy from Postgres, then compare counts with ClickHouse and report the difference.

Null characters and lone surrogates cannot be stored in `jsonb`. Events in ClickHouse can hold `\u0000` in the raw JSON string, so the target must not put event properties in `jsonb` without cleaning them. Person properties already in `jsonb` are safe.

## 1.5 Cohorts

`posthog_cohort`: `id` int, `team_id` (root team), `deleted`, `is_static`, `filters`, `groups` (oldest form), `query`, `version`, `count`, `cohort_type`, `kind`. Formats are in [06](06-query-and-filter-formats.md).

- **Dynamic**: copy the definition and let the target recompute. The stored members are in ClickHouse `cohortpeople`, valid only for `version = posthog_cohort.version`. Use them to compare results, not as data.
- **Static**: members are data and cannot be recomputed. They are in ClickHouse `person_static_cohort` (written first) and Postgres `posthog_cohortpeople`. Postgres can miss members (`products/cohorts/backend/.../static_reconciliation.py` repairs that). **Copy the union**: ClickHouse person uuids mapped through `posthog_person.uuid`, plus Postgres `person_id`s. Deduplicate, then report ids that match no person.
- A static cohort can also have `filters` or `query` from the day it was made. They are history. `is_static` decides.

## 1.6 Flags

`posthog_featureflag`: unique (team_id, key). Things that change evaluation: `filters`, `active`, `deleted`, `archived`, `ensure_experience_continuity`, `evaluation_runtime` (`server`, `client`, `all`), `bucketing_identifier` (`distinct_id`, `device_id`), `is_remote_configuration`, `has_encrypted_payloads`, plus rows in other tables: `posthog_featureflagevaluationcontext` with `posthog_evaluationcontext`, hash key overrides, cohorts named in filters, other flags named in filters, `posthog_grouptypemapping`, and person and group properties. Also read:

- `posthog_scheduledchange`: changes that will fire later. Pending ones (`executed_at IS NULL`) must be copied or reported.
- `posthog_experiment` (`feature_flag_id`, `exposure_cohort_id`), `posthog_survey` (`linked_flag_id`, `targeting_flag_id`, `internal_targeting_flag_id`), `posthog_earlyaccessfeature`: outside v1, but their flags must keep working.
- `posthog_featureflagoverride`: a legacy per-user override. Nothing at HEAD evaluates it. Report only.

A deleted flag has `deleted = true`. When a new flag takes its key, the deleted one is renamed to `<key>:deleted:<id>` (`products/feature_flags/backend/models/feature_flag.py`).

## 1.7 Insights, dashboards and content

| Table | Note |
| --- | --- |
| `posthog_dashboarditem` | **This is the insight table.** `short_id` is unique per team and is in shared URLs, so keep it. `query` is current, `filters` is legacy. `saved = false` rows are old query history: skip unless a tile uses them, and count them. `dashboard_id` is the old direct link from before tiles |
| `posthog_dashboard` | `filters`, `variables`, `breakdown_colors`, `deleted`, `restriction_level`. `share_token` and `is_shared` are legacy sharing |
| `posthog_dashboardtile` | One of `insight_id`, `text_id`, `button_tile_id`, `widget_id`. `layouts` = `{"sm": {x,y,w,h,minW,minH}, "xs": {...}}`. `deleted` is nullable: null means live. `filters_overrides` applies only to this tile |
| `posthog_text` | Text card, markdown up to 4000 characters |
| `posthog_insightvariable` | SQL variables, referred to by uuid in queries and by `code_name` in SQL |
| `posthog_sharingconfiguration` | `access_token` in public URLs, for one of dashboard, insight, recording or notebook. `posthog_sharepassword` has optional password hashes (Django format) |
| `posthog_annotation` | `scope`: `dashboard_item`, `dashboard`, `project`, `organization`, `recording`. `apply_all` is the legacy form |
| `posthog_action` | `steps_json` since 0409. Before that, one row per step in `posthog_actionstep` |
| `posthog_notebook` | `content` is ProseMirror JSON that embeds queries and recordings by id |
| `posthog_comment` | `scope` and `item_id` as text, no foreign key |
| `posthog_tag`, `posthog_taggeditem` | Old versions: one nullable FK column per type. HEAD: `content_type_id` with `object_id` or `object_uuid`, so join `django_content_type` |
| `posthog_eventdefinition`, `posthog_propertydefinition`, `posthog_eventproperty` | Property type: 1 event, 2 person, 3 group (with `group_type_index`), 4 session. Rebuildable from events except descriptions, owners, tags, verified and hidden state. See 1.8 |
| `posthog_uploadedmedia` | Metadata. The bytes are in object storage at `object_location`, prefix `media_uploads/`. Text cards and notebooks link to `/uploaded_media/<id>` |

## 1.8 Definition metadata that came from `ee/`

Descriptions, verified and hidden marks, owners and tags of definitions were stored in `ee_enterpriseeventdefinition` (`eventdefinition_ptr_id`) and `ee_enterprisepropertydefinition` (`propertydefinition_ptr_id`), which are multi-table children defined in `ee/`. HEAD copies them to `event_definitions_eventdefinitionmetadata` (`event_definition_id`) and `event_definitions_propertydefinitionmetadata` (`property_definition_id`), with `description`, `verified`, `verified_at`, `verified_by_id`, `hidden`, `updated_at`, `updated_by_id`, and for events `owner_id` and `default_columns` (`products/event_definitions/backend/migrations/0020_copy_missing_definition_metadata.py`, `products/event_definitions/backend/logic/definition_metadata.py`). `check` should prefer the new tables, then fall back to the `ee_` tables and read their columns from `information_schema`.

## 1.9 Deletes that are in progress

`posthog_asyncdeletion` holds deletes that were asked for but not yet done in ClickHouse: `deletion_type` 0 team, 1 person, 2 group, 3 and 4 cohort, 5 event; `delete_verified_at IS NULL` means the rows can still be there. **If you ignore this table, you bring back data that a user asked to erase. If you apply it too widely, you lose data**: a person uuid is made from team and distinct id, so the same uuid is in use again when that distinct id returns after the delete.

Load the open rows before the first page, and do not copy an event when one of these matches (`posthog/dags/deletes.py`, `_PERSON_ARM` to `_ADHOC_ARM`):

| Source | Event matches when | Limit in time |
| --- | --- | --- |
| type 0, team | `team_id` | None |
| type 1, person | team, and `person_id = key`. Or its distinct id has an override to `key` with the override's `_timestamp <= created_at` | `timestamp <= created_at` **and** (`inserted_at` is null **or** `inserted_at <= created_at`) |
| type 5, event | team, and `uuid = key` | **None.** The event can still have been in the queue when the delete was asked for |
| ClickHouse table `adhoc_events_deletion` (CH 0118) | team and `uuid`, for keys with `max(is_deleted) = 0` | `inserted_at` is null or `<= created_at` |

- `created_at` is that of the delete request. Without a column `inserted_at` (old versions) use `_timestamp` in its place.
- An event that the source received before the request (its own `created_at`) and stored after it is left out here, although the source keeps it: its person was deleted. Copy, clean-up and comparison have to use the same rule, or such an event blocks the migration for good.
- For the override take `argMax(person_id, version)` over the rows with `_timestamp <= created_at`, per request. An override made after the request does not count. ClickHouse may have merged the older version away; then only the newer one is seen, and the event is kept. Report how many events that could concern: stored person differs, and the only override is newer than the request.
- Type 2 (group): older code deletes events with `$group_<group_type_index> = key`, without a limit in time (`posthog/models/async_deletion/delete_events.py`). HEAD neither makes nor works off such rows. If open ones exist, stop and ask. Types 3 and 4 concern only `cohortpeople`.
- **Load the requests again after the last page**, now also those that were finished in the meantime (`created_at` or `delete_verified_at` after the start of the first pass; for the ClickHouse table `deleted_at`). Remove matching copied rows (`version = 0`) at the target. The source may have deleted them after we read them.
- Deletes that a user asks for at our side during the migration must be in the same list. The target keeps them in `person_deletions` and `event_deletions`.

Newer versions also have `posthog_datadeletionrequest`. Report open rows in all three.

## 1.10 Stable, resumable reading

Use keyset pagination, never `OFFSET`:

```sql
SELECT <explicit columns> FROM posthog_person
WHERE team_id = $1 AND id > $2 ORDER BY id LIMIT $3;
```

| Table | Cursor |
| --- | --- |
| person | (team_id, id). The primary key on partitioned installs is (team_id, id), on others `id` |
| person distinct id | `id`, or (team_id, distinct_id) which has the unique index |
| tables with an integer key | `id` |
| tables with a random uuid key | the uuid itself. The order means nothing, but it is stable |

A cursor on `id` misses rows that **change** behind it. For persons run a second pass after capture stops: compare `version` per (team_id, id) with what was copied. For metadata, which is small, copy it all again in one `REPEATABLE READ, READ ONLY` transaction. Avoid holding one snapshot open for hours: it stops vacuum on a live source.

For a Postgres database of a few GB: pages of 5,000 rows (1,000 for persons, whose properties can be 640 KB each), one connection, `statement_timeout` of 60 s and `default_transaction_read_only = on`. The full copy takes minutes, so prefer simple passes to clever change tracking.
