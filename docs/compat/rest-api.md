# PostHog's REST API for events, persons and groups

What scripts and tools that were written for PostHog find here. The full list of our endpoints
is in `web/openapi.json`, or at `/api/openapi.json` of a running server.

## Access

- A personal API key (`phx_…`) in the header `Authorization: Bearer …`, with PostHog's scopes:
  `query:read` for events, `person:read` and `person:write`, `group:read` and `group:write`.
  Keys that were copied from PostHog keep working.
- Not here: the key as `?personal_api_key=` or in the body. Keys in addresses end up in logs.
- `/api/projects/:id/…` and `/api/environments/:id/…` are the same, except for the project and
  the environment themselves. `:id` is that of the environment (PostHog's `team_id`), or
  `@current` for the one that the user opened last.
- `/api/event/`, `/api/person/` and `/api/cohort/` are those of `@current`.
- With or without a slash at the end.

## Events

| Address | Here |
|---|---|
| `GET events/` | Yes: `event`, `person_id` (uuid or number), `distinct_id`, `action_id`, `properties`, `before`, `after`, `orderBy`, `limit` (at most 1,000), `offset` (at most 50,000), `include_person`. The last 24 hours if there is no `after`, with PostHog's header `X-PostHog-Events-Default-After` |
| `GET events/:uuid/` | Yes, with `include_person` |
| `GET events/values/` | Yes: `key`, `value`, `event_name` (once; several in `event_names`, with commas). Of the last 7 days |
| `?format=csv` | No. Use a query, or the export of the events page |
| `select`, `where` | Ignored, as in PostHog. Use `POST query/` with an `EventsQuery` |

Differences: `next` names the last event by its uuid as well as its time, so that two events of
the same moment are not lost between pages. PostHog's skips the second one. `person_id` in
`next` stays as it was given.

## Persons

| Address | Here |
|---|---|
| `GET persons/` | Yes: `search`, `email`, `distinct_id`, `properties`, `limit`, `cursor`. PostHog's `offset` is not read: follow `next` |
| `GET`, `PATCH`, `DELETE persons/:id/` | Yes. `:id` is the uuid or the number. `?delete_events=true` works. `delete_recordings` and `keep_person` are refused with 400, so that nobody thinks that it was done |
| `POST persons/bulk_delete/` | Yes, by `ids` or `distinct_ids`, at most 1,000 |
| `GET persons/deletion_status/` | Yes: `status`, `person_uuid`, `limit`, `offset` |
| `POST persons/batch_by_distinct_ids/`, `batch_by_uuids/` | Yes, at most 200 |
| `POST persons/:id/update_property/`, `delete_property/` | Yes |
| `POST persons/:id/split/` | Yes |
| `POST persons/:id/merge/` | Ours. PostHog merges only with events |
| `GET persons/values/` | Yes |
| `GET persons/cohorts/?person_id=` | As `persons/:id/cohorts/` |
| `persons/:id/delete_events/`, `delete_recordings/` | No |
| `persons/activity/`, `persons/:id/activity/` | No. `projects/:id/activity_log/` has these changes |
| `persons/:id/properties_timeline/`, `persons/properties_at_time/` | No |
| `persons/funnel/`, `persons/trends/` | No. Use `POST query/` with an `ActorsQuery` |
| `?format=csv` | No |

## Groups

| Address | Here |
|---|---|
| `GET groups/`, `groups/find/`, `groups/property_values/` | Yes |
| `POST groups/update_property/`, `delete_property/` | Yes |
| `GET groups_types/`, `PATCH groups_types/update_metadata/` | Yes |
| `POST groups/`, `GET groups/related/`, `property_definitions/`, notes | No. Groups are made with `$groupidentify` |

## Deleted data

`event_retention_days` in `PATCH /api/environments/:id/` deletes events that are older, every
day. It is null at first: everything stays. PostHog's field is `event_retention_months`, which is
not taken over: its default of 84 months would delete events that nobody chose to delete.
