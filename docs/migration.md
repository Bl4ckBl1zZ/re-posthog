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
   more, ends the migration, and prints how to go back: [below](#going-back-to-the-old-instance).
   After a change of DNS some clients send to the old instance for hours or days more. If there are
   any, it says so: run `migrate cutover --finish` once more when they have stopped, which brings
   their events. Do not turn the old instance off before that.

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
6. **`migrate rollback`** again, until it says that no event is only here. With DNS some clients
   come here for hours more: their events are forwarded.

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

| Client | What it does while nobody answers, or with a 5xx |
|---|---|
| posthog-js | Tries again after 3, 6, 12 … seconds, up to ten times. The page must stay open |
| posthog-node | Tries four times within about a second, and then **loses these events** |

So let the proxy change its target without a pause: a reload of nginx, Caddy or Traefik does that.
If there must be a pause, answer 503 with `Retry-After: 30`, which the server SDKs respect.

### Coming here again

Do not start from zero. The copies know what they have brought.

1. `migrate copy`, `copy --events` and `copy --recordings`: they bring only what is new.
2. `migrate verify`, `verify --events` and `verify --recordings`. The results from the first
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
| A user was turned off, a key taken back, a role lowered here | Stays so. A finding tells if the old instance has given more rights since |
| Secrets of destinations and batch exports that were entered here | They stay |

### What is remembered of deleted people

When somebody deletes a person here with their events, this instance keeps a hash of each of the
person's distinct ids for a while. Without it, a later copy would bring the events back from the old
instance. The hash is made with `SECRET_KEY`; the id itself is not kept.

- **How long:** during the migration, and for 30 days after the cutover. Then a weekly job removes
  all of them, so the last ones are gone after 37 days at most. `migrate cutover --finish` says so.
- **Earlier:** `migrate close` gives up the way back and removes them at once.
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
