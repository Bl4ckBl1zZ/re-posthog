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
| Slack: destinations, subscriptions, channels of alerts | Copied with the name of the channel, and off until somebody enters the address of an incoming webhook. The page asks for it |
| Other destinations, such as HubSpot | Not copied. A finding has the name of the template: use a webhook or an HTTP request |
| Batch exports to S3 | Copied and **off, also after the cutover**. The page says what to check, and has a button to start |
| Experiments, holdouts, shared metrics | The same, with their conclusions. For metrics of the older forms see below |
| Error tracking: issues, rules, releases, source maps, and the code around old errors | The same, with the gaps below |
| Surveys | The same, with their public pages. Nobody who has answered is asked again. Summaries by AI are not copied |
| Web analytics: channels, path cleaning, pinned actions as goals | The same |
| AI prompts, early access features | The same |

### Gaps in error tracking

| At the source | Here |
|---|---|
| An issue or a grouping rule is assigned to a role | Assigned to its member if the role has exactly one who can log in. Otherwise to nobody, and the report names the role |
| A rule assigns new issues to a role | The same with one member. Otherwise not copied, and the role is named |
| An archived issue, or one that waits for a release | Resolved. A new event opens it again |
| Severity of issues | Not copied yet. The report counts them |
| Rules for severity and tags, bypass rules, tags, tickets elsewhere, limits, settings for sudden increases, history and summaries by AI | Not copied. The report counts them |
| Symbols of iOS, Android and Hermes | Copied, but not used |

### Metrics of old experiments

PostHog had two older forms of metrics (`ExperimentTrendsQuery` and `ExperimentFunnelsQuery`, and before
them the filters of an insight) and calculates them no more. They are converted as PostHog's own
button does it. **The numbers can differ from those that PostHog showed before**, and the page says so:

- Funnel: now measured against everybody exposed, before against the first step.
- Trend: now all events of a person after the first exposure, before the events that carried the
  variant.

A metric stays as it was if the conversion would count something else: an exposure query of its own,
exclusions, a funnel by group, a breakdown, a formula, several series, filters of the whole insight, a
data warehouse, or an average, lowest or highest value. The page has a note instead of numbers. The old
definition of a converted metric stays in the database, in `converted_from`. Conclusions stay, and
nothing is judged again.

## Do these things by hand after the move

`migrate cutover --finish` prints this list with the real names. So does `migrate cutover` once nothing is
open, before you finish. What is done already is not in it.

1. Slack: make an app with incoming webhooks, and enter an address for each channel at the destinations,
   subscriptions and alerts that are named.
2. Batch exports: check the bucket, the folder, the format and the access key, then switch each one on.
3. Destinations without a template here, such as HubSpot: make them again as a webhook or an HTTP request.
   Those with something that does not exist here are off, and their page says what to change.
4. Experiments: make the metrics again that have the note.
5. Error tracking: assign the issues and rules of the roles that are named.
6. Alerts that look for unusual values in a way that does not exist here: choose another one.
7. Tell people without a password here to use "Forgot password". `migrate check` counts them.
8. Open one alert and one destination, and press "Send a test".

## What `verify` compares

- Every copied row: it is as it was written. A difference in keys, tokens, flags or cohorts
  stops the cutover until it is accepted, also if somebody has made it here on purpose. Other
  changes are listed. Sealed secrets must open with the current `SECRET_KEY`.
- Every group. Those that differ are listed. Groups that are gone at the source stay here.
- Every person: properties, distinct ids, and whether the person is identified.
- Flags: results for 300 persons of each environment, with the rows of both sides. With
  `--old-flags` also those of the old server, for 50 persons. It gets no events from that.
- Code around old errors: a sample of 500 frames.
- Metrics of experiments that were converted are listed as not comparable.
- Insights: the numbers of each saved one for the same 30 days, which are over. Other days:
  `--from 2026-01-01 --to 2026-01-31`. This needs `MIGRATE_SOURCE_API_URL` and a personal API
  key in `MIGRATE_SOURCE_API_KEY`. Without them it says that they were not compared.

## Several environments in one project

A flag belongs to one environment. SDKs get it only with the token of that environment, there
and here. So it is not copied to the others, where it would switch features on.
