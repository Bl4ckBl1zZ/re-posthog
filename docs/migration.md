# Moving from PostHog

`analytics migrate` moves an existing self-hosted PostHog to this instance while both run.
The old one is only read. `analytics migrate --help` lists the settings and the logins that
the tool needs. What is read from where: [compat/migration](compat/migration).

**To do it, follow [move-runbook.md](move-runbook.md)**: every command from the preparation to the end,
for a PostHog under Dokploy. This page explains what the steps do.

## In order

1. **`migrate check`** says what would be lost, change or stop the migration. Solve each
   blocker, or accept it with its number: `migrate accept 12`. `migrate findings` lists them.
2. **`migrate copy`** brings organisations, projects, users, keys, persons, groups, flags,
   cohorts, insights and dashboards, and the products below. The instance must be empty: nobody
   has signed up.
3. **Mirror.** Set `MIRROR_URL` to the old instance and send clients here. The tokens are the
   same. Every event goes to both, so either can be left. Logs and traces too, see below. Add the
   [file for countries](install.md#3-countries-and-cities) first, or new events have none here.
4. **`migrate copy --events`** and **`migrate copy --recordings`** bring the history,
   and **`migrate copy --logs`** logs and traces.
5. **`migrate copy`** again, as often as you like, then **`migrate verify`**.
6. **`migrate cutover`** lists what is still open, and logs that nobody has copied yet. With `--finish` it copies and compares once
   more, ends the migration, and prints how to go back: [below](#going-back-to-the-old-instance).
   After a change of DNS some clients send to the old instance for hours or days more. If there are
   any, it says so: run `migrate cutover --finish` once more when they have stopped, which brings
   their events. Do not turn the old instance off before that.

Every step goes on where it was interrupted.

**What the copy of recordings needs.** The command needs up to 512 MB of memory beside the server:
that much only for a file of nearly 256 MB in one of the formats from before 2023 (v1 and LTS), which
is unpacked as a whole. It also needs 1 GB free in `DATA_DIR` beyond the recordings themselves, for
the parts of large recordings while it reads them. The server's own log is on the same disk.
`migrate check` counts the recordings in the older formats, and says if there is too little space.

**With little memory.** A server with 5 to 9 GB available can copy in a [small mode](move-runbook.md#only-with-5-to-9-gb-small-mode): slower, and AI events over 25 MB
are put aside. Each is named, and they block the end of the move until they are copied with more memory. It was [run once with made-up data](move-runbook.md#3-logins-and-settings), and is in v0.1.1, not in v0.1.0. There,
one AI event of up to 25 MB can need about 2.2 GB in a rare case (calculated), and the copy stops at it if the command has less.

**Events that nobody needs** can be [left out by name](move-runbook.md#only-if-you-want-to-leave-events-out). They are counted and stay at the source, and insights that use them show
less for the time before the move. It was [run once with made-up data](move-runbook.md#3-logins-and-settings), and is in v0.1.1, not in v0.1.0.

If a store does not answer, the copy says so, stores nothing of that recording, and repeats it in
the next run. A recording that `migrate verify --recordings` finds damaged here, or with other
events than at the source, is replaced by the next `migrate copy --recordings`. What was recorded
here itself is never replaced.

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

## Going back to the old instance

Nothing is deleted at the old instance, so it can take over again. Keep it running, and keep the
mirror on, for at least two weeks after the cutover. While the mirror is on, the old instance gets
every event and recording, and going back loses none of them.

1. **`migrate rollback`** only looks. It names what was changed here since the cutover: users,
   keys, flags, deleted persons, and so on. It also counts the events and recordings that the old
   instance does not have. `--list FILE` writes each of them into a file.
2. **People and keys first.** At the old instance, turn off the users who were turned off here,
   take back the keys that were taken back here, and lower the same roles. Otherwise they work
   again.
3. **Repeat there** the deletions of persons, events and recordings, and the changes of flags.
   Users, keys, flags and dashboards that were made here do not exist there.
4. **`migrate rollback --start`** switches off here the alerts, subscriptions, destinations and
   batch exports that were copied, so that nobody gets anything twice. It lists what was made
   here and goes on sending: switch that off by hand. Look at the old instance that its own are on.
5. **Switch the clients** to the old instance, in DNS or in the proxy. Do not leave a gap in which
   neither answers (see below). Keep this instance and its mirror running.
6. **`migrate rollback`** again, until it says that no event is only here, and none is set aside.
   With DNS some clients come here for hours more: their events are forwarded.

### If the mirror was off

Then the events since the cutover are only here. Set `MIRROR_URL` and `MIRROR_MARKER` and run
**`migrate rollback --send-events`**. It sends exactly the events that the old instance lacks, with
their uuid and time, over its public address like a client. Run it again after a stop: nothing is
doubled. It leaves out what was deleted here. Know before you start:

- The old instance sets the properties of persons in the order in which events arrive. A value
  that is sent now replaces a newer one that it has.
- Its destinations and webhooks fire for these events, although they are old. Switch them off for
  that time if that is wrong.
- Recordings cannot be sent. They stay here, where you can still watch them.

### While the address is switched

**No request needs to fail.** The old and the new server both run and both take events, so it does
not matter which of them a client reaches. `migrate` stops neither. Change the target in the proxy
or in DNS while both run, and turn nothing off until no client uses the old address any more. If
there is a pause all the same:

| Client | What it does while nobody answers, or with a 5xx |
|---|---|
| posthog-js | Tries again after 3, 6, 12 … seconds, up to ten times. The page must stay open |
| posthog-node | Tries four times within about a second, and then **loses these events** |

A reload of nginx, Caddy or Traefik makes no pause, a restart does. If there must be one, answer 503 with `Retry-After: 30`, which the server SDKs respect.

### Coming here again

Do not start from zero. The copies know what they have brought.

1. `migrate copy`, `copy --events`, `copy --recordings` and `copy --logs`: they bring only what is new.
2. `migrate verify`, `verify --events`, `verify --recordings` and `verify --logs`. The results from the first
   time do not count any more.
3. Switch the clients, with the mirror on, then `migrate cutover --finish`. It starts again what
   the rollback has switched off, but not what somebody has switched off by hand.

| Since the first cutover | What the second move does |
|---|---|
| A setting was changed only at the old instance | It comes here |
| A setting was changed only here | It stays |
| A setting was changed on both sides | **The old instance's value counts.** Yours is kept in the table `migration_replaced`, and the finding names it. Secrets are not kept there |
| A property of a person or group was changed on both sides | The old instance's value counts. The finding counts them |
| Something was made here | It stays |
| A person was deleted here, with the events | Stays deleted. Repeat the deletion there in any case: what they do there later is copied. After 30 days see below |
| A user was turned off, a key taken back, a role lowered here, or a key, a shared link or an organization limited further | Stays so. A finding tells if the old instance has given more rights since |
| Secrets of destinations and batch exports that were entered here | They stay |

### What is remembered of deleted people

Whoever deletes their account here stays away: a later copy leaves out users, invitations and recipients of
subscriptions and e-mails with their address, and names them, so that you delete them at the old instance too. For
that a hash of the address is kept, as below. If the person makes an account here again, the address is copied again.

When somebody deletes a person here with their events, this instance keeps a hash of each of the
person's distinct ids for a while. Without it, a later copy would bring the events back from the old
instance. The hash is made with `SECRET_KEY`; the id itself is not kept.

- **How long:** during the migration, and for 30 days after the cutover. Then a weekly job removes
  all of them, so the last ones are gone after 37 days at most. `migrate cutover --finish` says so.
- **Earlier:** `migrate close` gives up the way back and removes them at once. It also empties
  `migration_replaced`, the only record of the values that the old instance's have replaced here.
  Look at it before, and copy what you still need. Without `close` that table stays.
- **After that** a second move does not copy events as long as people were deleted here: it could
  not leave out all of theirs. Delete them at the old instance too and wait until it has done it, or
  accept it with `migrate copy --events --deleted-people-may-return`.

There is no way back once the old instance is deleted or its disks are used for something else.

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
| Saved views and sampling rules of logs, saved views of traces | The same |
| Alerts on logs with Discord, Teams and webhooks | An alert on an insight that counts the logs. It fires at the same numbers, also for "3 of the last 5 checks", and tells once. Nobody is told that it has ended. One for each service or level fires for all together. One with a filter that does not exist here is not copied, and is in the list of things to do |

## Logs and traces

`migrate copy --logs` brings what is not older than the new project keeps it: 14 days, or what
the old project had set. It says for each environment how many rows were too old. To bring more,
set a longer time under Logs, Settings first. 20 million logs of about 1 KB took 18 minutes
without a speed limit, and 7 GB of disk until ClickHouse had merged them, then 3 GB. The copy can
be stopped and repeated: a row keeps its id, and only rows that are not here are stored. `migrate verify --logs` compares the ids and
lists the numbers by service and day. It also compares the contents of about 1,000 logs and 1,000
spans of each day, others at each run, and names the fields that differ. Not all of them, since the
old server would have to read everything once more. `cutover --finish` does both once more. Saved views and
the attributes that link persons and sessions come with `migrate copy`.

- **The mirror.** With `MIRROR_URL`, uploads to `/i/v1/logs` and `/i/v1/traces` go to the old
  instance too. There each row has the attributes `$mirrored_by` and `$mirrored_uuid`, by which
  the copy leaves it out and `verify` finds it here. Do not send the same logs to both sides
  yourself: nothing would tell the two apart, and the copy would bring them again.
- **Going back.** The old instance then has the logs from between, except those in the list of
  warnings (`mirror_given_up`, stream `logs`). PostHog removes no doubles, so an upload whose
  answer was not clear is not sent again and may be missing there. After a crash of this
  instance, up to 4 uploads may be there twice. Here nothing is missing or double.
  `migrate rollback` counts the logs and spans that are only here, before you decide. They stay
  here: `--send-events` sends events only.
- If the old instance is away for so long that the log on disk gets nearly full, the older half
  of what waits is not sent. PostHog also changes the time of logs that arrive more than 24
  hours late.
- Not copied: rules for retention, signing secrets, metrics, and
  the message of the status of a span, which PostHog does not store.

### Gaps in error tracking

| At the source | Here |
|---|---|
| An issue or a grouping rule is assigned to a role | Assigned to its member if the role has exactly one who can log in. Otherwise to nobody, and the report names the role |
| A rule assigns new issues to a role | The same with one member. Otherwise not copied, and the role is named |
| An archived issue, or one that waits for a release | Resolved. A new event opens it again |
| A rule for a tag that asks an AI | Not copied, and named |
| Colours of tags, bypass rules, tickets elsewhere, limits, settings for sudden increases, history and summaries by AI | Not copied. The report counts them |
| Symbols of Android, Hermes, iOS and native code | The same, and used as source maps are |
| Bundles with the sources of Java and Kotlin | Copied, but not used |

### Empty filters in insights

An empty filter in a saved insight, such as a row that nobody filled in, is not counted by the insight here and `migrate check` does not name it:
all other filters stay, but an insight that PostHog refuses because of it can show numbers here.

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
2. Batch exports: check the bucket, the folder, the format and the access key. An hour, a time zone and a first
   or last day do not come along, and the list names them: files here are for whole hours or days in UTC. Then
   switch each one on, not before its first day, and switch it off after its last.
3. Destinations without a template here, such as HubSpot: make them again as a webhook or an HTTP request.
   Those with something that does not exist here are off, and their page says what to change.
4. Experiments: make the metrics again that have the note.
5. Error tracking: assign the issues and rules of the roles that are named, and make a rule with a filter for
   each tag that asked an AI.
6. Alerts that look for unusual values in a way that does not exist here: choose another one.
7. People whose second factor was a passkey, and who have no authenticator app: passkeys do not work here, so
   their password does not come along either. Send each a link for a new password (Members and invites, or
   `analytics reset-password <email>`). They then have to set up an authenticator app. Whoever does that at
   PostHog before the move keeps the password.
8. Tell people without a password here to use "Forgot password". `migrate check` counts them.
9. Open one alert and one destination, and press "Send a test".

## What `verify` compares

- Every copied row: it is as it was written. A difference in keys, tokens, flags or cohorts
  stops the cutover until it is accepted, also if somebody has made it here on purpose. Other
  changes are listed. Sealed secrets must open with the current `SECRET_KEY`.
- Every group. Those that differ are listed. Groups that are gone at the source stay here.
- Every person: properties, distinct ids, and whether the person is identified.
- Flags: results for 300 persons of each environment, with the rows of both sides. With
  `--old-flags` also those of the old server, for 50 persons. It gets no events from that. Left
  out are persons with properties of over 2 MB in memory or that are no JSON object, and those
  without a distinct id: notes say how many of each.
- Code around old errors: a sample of 500 frames.
- Metrics of experiments that were converted are listed as not comparable.
- Cohorts: which ones cannot be calculated here. Those that flags use stop the cutover.
- Insights: the numbers of each saved one for the same 30 days, which are over. Other days:
  `--from 2026-01-01 --to 2026-01-31`. This needs `MIGRATE_SOURCE_API_URL` and a personal API
  key in `MIGRATE_SOURCE_API_KEY`. Without them it says that they were not compared.

## Several environments in one project

A flag belongs to one environment. SDKs get it only with the token of that environment, there
and here. So it is not copied to the others, where it would switch features on.
