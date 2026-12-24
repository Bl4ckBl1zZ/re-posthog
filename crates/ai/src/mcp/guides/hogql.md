# Queries in HogQL

HogQL is ClickHouse SQL over the data of one project. The project is added by itself.

- `events`: `event`, `timestamp`, `distinct_id`, `person_id`, `$session_id`, `properties.<name>`,
  `person.properties.<name>`. Names with other letters go in quotes: `properties."my name"`.
- `persons`: `id`, `created_at`, `properties.<name>`
- `sessions`: `session_id`, `$start_timestamp`, `$session_duration`, `$entry_current_url`,
  `$channel_type`
- `groups`: `index`, `key`, `properties`
- `cohort_people`: `person_id`, `cohort_id`
- `logs` and others: `SELECT table_name FROM system.information_schema.tables`
- What people have made here: `system.insights`, `system.dashboards`, `system.feature_flags`,
  `system.experiments`, `system.surveys`, `system.cohorts`, `system.actions` and more. Their
  columns are in `system.information_schema.columns`.

Rules that save time:

- Always limit events by `timestamp`: `timestamp > now() - INTERVAL 7 DAY`.
- Properties are text. Compare numbers with `toFloat(properties.price) > 10`.
- Count people with `count(DISTINCT person_id)`, not by `distinct_id`.
- Without a `LIMIT` there is one of 100 rows. Ask for sums rather than single rows.

```sql
SELECT toStartOfDay(timestamp) AS day, count(DISTINCT person_id) AS people
FROM events
WHERE event = '$pageview' AND timestamp > now() - INTERVAL 30 DAY
GROUP BY day ORDER BY day
```
