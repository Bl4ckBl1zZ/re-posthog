# Moving from PostHog

`analytics migrate` moves an existing self-hosted PostHog to this instance while both run.
The old one is only read. `analytics migrate --help` lists the settings and the logins that
the tool needs. What is read from where: [compat/migration](compat/migration).

## In order

1. **`migrate check`** says what would be lost, change or stop the migration. Solve each
   blocker, or accept it with its number: `migrate accept 12`. `migrate findings` lists them.
2. **`migrate copy`** brings organisations, projects, users, keys, persons, groups, flags,
   cohorts, insights and dashboards, and the products below. The instance must be empty: nobody
   has signed up.
3. **Mirror.** Set `MIRROR_URL` to the old instance and send clients here. The tokens are the
   same. Every event goes to both, so either can be left.
4. **`migrate copy --events`** and **`migrate copy --recordings`** bring the history.
5. **`migrate copy`** again, as often as you like, then **`migrate verify`**.
6. **`migrate cutover`** lists what is still open. With `--finish` it copies and compares once
   more, ends the migration, and prints how to go back. `migrate rollback` prints it again.

Every step goes on where it was interrupted.

## A later copy

It brings what has changed at the source since the last one. What somebody has changed here
stays, and is listed.

| At the source since the last copy | Here |
|---|---|
| A property of a person or group has changed or was removed | The same, unless it was changed here too |
| A person was deleted | Deleted, with the events if that was asked for there |
| Persons were merged or split | Merged, or the distinct id goes to the other person |
| A member left a static cohort | Leaves it here. Members that were removed here stay out |
| A flag, insight or another object was deleted | Deleted, unless it was changed here |

If more than a fifth of the persons, and more than 100, are gone at the source, none is
deleted. `migrate copy --allow-many-deletes` does it.

Events that the source has promised to delete, and still has, are left out of the history.

## Alerts, reports, destinations and other products

Alerts, subscriptions and destinations arrive **switched off**, since the old instance still sends
the same. `migrate cutover --finish` starts those that are on there. Do not switch them on before:
people would get everything twice. `verify` warns about it.

| At the source | Here |
|---|---|
| Alerts with people, webhooks, Discord and Teams | The same |
| Subscriptions by e-mail | The same |
| Destinations made from the templates for webhooks, Discord, Teams and e-mail | The same. Own code is never copied |
| Slack | Destinations stay off until somebody enters the address of an incoming webhook. Add it to alerts and subscriptions by hand |
| Other destinations, such as HubSpot | Not copied. A finding has the name of the template: use a webhook or an HTTP request |
| Batch exports to S3 | Copied and **off, also after the cutover**. Look at the folder and the format, then switch them on |
| Experiments, holdouts, shared metrics | The same. Metrics of the older forms give no result: make them again |
| Issues, rules, releases and source maps of error tracking | The same. Roles are not assignees here |
| Surveys | The same, with their public pages. Nobody who has answered is asked again. Summaries by AI are not copied |
| Web analytics: channels, path cleaning, pinned actions as goals | The same |
| AI prompts, early access features | The same |

## What `verify` compares

- Every copied row: it is as it was written. A difference in keys, tokens, flags or cohorts
  stops the cutover until it is accepted, also if somebody has made it here on purpose. Other
  changes are listed. Sealed secrets must open with the current `SECRET_KEY`.
- Every group. Those that differ are listed. Groups that are gone at the source stay here.
- Every person: properties, distinct ids, and whether the person is identified.
- Flags: results for 300 persons of each environment, with the rows of both sides. With
  `--old-flags` also those of the old server, for 50 persons. It gets no events from that.
- Insights: the numbers of each saved one for the same 30 days, which are over. Other days:
  `--from 2026-01-01 --to 2026-01-31`. This needs `MIGRATE_SOURCE_API_URL` and a personal API
  key in `MIGRATE_SOURCE_API_KEY`. Without them it says that they were not compared.

## Several environments in one project

A flag belongs to one environment. SDKs get it only with the token of that environment, there
and here. So it is not copied to the others, where it would switch features on.
