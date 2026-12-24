import { useQuery } from '@tanstack/react-query'
import { ChartLine, LayoutDashboard } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type QueryNode, useQueryRun } from '@/api/query'
import { useCurrentProject, useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { ConfirmDialog, Dialog } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { QueryView } from '@/components/query-view'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { preflightQuery } from '@/features/auth/api'
import { dashboardQuery } from '@/features/dashboards/api'
import { InsightResult } from '@/features/insights/insight-result'
import { membersQuery } from '@/features/settings/api'
import { cx } from '@/lib/cx'
import { formatDateTime, plural } from '@/lib/format'

import { hostOf } from './address'
import {
  channelLabel,
  CHANNELS,
  createSubscription,
  FREQUENCIES,
  type Source,
  type Subscription,
  updateSubscription,
  watchedInsightQuery,
} from './api'
import { innerQuery } from './insight-facts'
import { capital, dayGroup, describeRecurrence, hasDays, nextDelivery, WEEKDAYS } from './recurrence'
import { SourcePicker } from './source-picker'
import {
  MAX_INSIGHTS,
  type StoredWebhook,
  subscriptionProblems,
  type SubscriptionStep,
  type SubscriptionValues,
  toSubscriptionInput,
  toSubscriptionValues,
  withFrequency,
} from './subscription-values'
import { difference } from './values'
import { Footer, Steps } from './wizard'

interface SubscriptionDialogProps {
  /** The one to change, or null for a new one. */
  subscription: Subscription | null
  /** What a new one sends. Without it, people choose. */
  source?: (Source & Pick<SubscriptionValues, 'kind'>) | undefined
  onClose: () => void
  onSaved: (subscription: Subscription) => void
}

type Edit = (next: Partial<SubscriptionValues>) => void

/** Makes a subscription step by step, or changes one in a single form. */
export function SubscriptionDialog({ subscription, ...props }: SubscriptionDialogProps) {
  return subscription ? <EditSubscription subscription={subscription} {...props} /> : <NewSubscription {...props} />
}

const STEPS = [
  { value: 'content', label: 'What to send', description: 'Choose the report content to include.' },
  { value: 'delivery', label: 'Notify', description: 'Choose who to notify about this subscription.' },
  { value: 'schedule', label: 'Schedule', description: 'Choose when to send this subscription.' },
  { value: 'review', label: 'Review', description: 'Check the delivery details before creating the subscription.' },
] as const

function NewSubscription({ source, onClose, onSaved }: Omit<SubscriptionDialogProps, 'subscription'>) {
  const { team } = useCurrentProject()
  const zone = team.timezone
  const me = useMe()
  const [before] = useState(() => ({
    ...toSubscriptionValues(null, me.email, zone),
    ...(source && { kind: source.kind, source: source.id, title: source.name.slice(0, 100) }),
  }))
  const [values, setValues] = useState(before)
  const [sourceName, setSourceName] = useState(source && (source.name || `Untitled ${source.kind}`))
  const [sendNow, setSendNow] = useState(true)
  const [index, setIndex] = useState(0)
  const [showsProblem, setShowsProblem] = useState(false)
  const [leaving, setLeaving] = useState(false)
  const edit: Edit = (next) => setValues((now) => ({ ...now, ...next }))
  const save = useMutation({
    mutationFn: () => createSubscription(team.id, { ...toSubscriptionInput(values, zone), enabled: true, send_test_now: sendNow }),
    onSuccess: onSaved,
  })
  const step: SubscriptionStep = STEPS[index]!.value
  const problems = subscriptionProblems(values)
  const goTo = (target: number) => {
    const stop = target > index ? STEPS.slice(0, target).findIndex(({ value }) => problems[value] !== undefined) : -1
    setShowsProblem(stop >= 0)
    setIndex(stop >= 0 ? stop : target)
  }
  const isChanged = JSON.stringify(values) !== JSON.stringify(before)
  const leave = () => (isChanged ? setLeaving(true) : onClose())
  return (
    <Dialog open sticky={isChanged} size="lg" closable={!save.isPending} onOpenChange={(next) => !next && leave()} title="New subscription">
      <Form<object> error={save.error} onSubmit={() => (step === 'review' ? save.mutate() : goTo(index + 1))}>
        <Steps
          steps={STEPS}
          current={index}
          canOpen={(at) => at < index || STEPS.slice(0, at).every(({ value }) => problems[value] === undefined)}
          onOpen={goTo}
        />
        <div>
          <h3 className="text-base font-semibold">{STEPS[index]!.label}</h3>
          <p className="text-xs text-muted">{STEPS[index]!.description}</p>
        </div>
        {step === 'content' && (
          <>
            {source ? (
              <p className="flex items-center gap-2 font-semibold wrap-anywhere">
                <SourceIcon kind={source.kind} />
                {sourceName}
              </p>
            ) : (
              <SourceFields
                values={values}
                name={sourceName}
                onKind={(kind) => {
                  setSourceName(undefined)
                  edit({ kind, source: null, insights: [] })
                }}
                onSource={({ id, name }) => {
                  // The name follows the choice until somebody has typed one.
                  const isOwn = values.title !== '' && values.title !== sourceName?.slice(0, 100)
                  setSourceName(name || `Untitled ${values.kind}`)
                  edit({ source: id, insights: [], ...(!isOwn && { title: name.slice(0, 100) }) })
                }}
              />
            )}
            <ContentFields values={values} edit={edit} />
            <SendNow checked={sendNow} onChange={setSendNow} />
          </>
        )}
        {step === 'delivery' && <DeliveryFields values={values} edit={edit} stored={undefined} />}
        {step === 'schedule' && <ScheduleFields values={values} onChange={setValues} zone={zone} />}
        {step === 'review' && <Review values={values} sendNow={sendNow} zone={zone} />}
        <Footer>
          <span role="status" className="min-w-0 flex-1 text-xs text-danger">
            {showsProblem && problems[step]}
          </span>
          <Button disabled={save.isPending} onClick={() => (index === 0 ? leave() : goTo(index - 1))}>
            {index === 0 ? 'Close' : 'Back'}
          </Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            {step === 'review' ? 'Create subscription' : 'Continue'}
          </Button>
        </Footer>
      </Form>
      <ConfirmDialog
        open={leaving}
        onOpenChange={setLeaving}
        title="Discard subscription changes?"
        confirmLabel="Discard changes"
        cancelLabel="Keep editing"
        onConfirm={onClose}
      >
        Your subscription configuration will be lost.
      </ConfirmDialog>
    </Dialog>
  )
}

function EditSubscription({ subscription, onClose, onSaved }: Omit<SubscriptionDialogProps, 'source'> & { subscription: Subscription }) {
  const { team } = useCurrentProject()
  const zone = team.timezone
  const me = useMe()
  const [before] = useState(() => toSubscriptionValues(subscription, me.email, zone))
  const [values, setValues] = useState(before)
  const [sendNow, setSendNow] = useState(false)
  const [problem, setProblem] = useState<string>()
  const edit: Edit = (next) => {
    setProblem(undefined)
    setValues((now) => ({ ...now, ...next }))
  }
  const { target_type: target, target_value: host, needs_address } = subscription
  const stored = target !== 'email' && !needs_address ? { target, host } : undefined
  const changes = difference(toSubscriptionInput(values, zone), toSubscriptionInput(before, zone))
  const isDirty = Object.keys(changes).length > 0 || sendNow
  const save = useMutation({
    mutationFn: () => updateSubscription(team.id, subscription.id, { ...changes, send_test_now: sendNow }),
    onSuccess: onSaved,
  })
  return (
    <Dialog open sticky={isDirty} size="lg" closable={!save.isPending} onOpenChange={(next) => !next && onClose()} title="Edit subscription">
      <Form<object>
        error={save.error}
        onSubmit={() => {
          const { content, delivery, schedule } = subscriptionProblems(values, stored)
          // One that has never had a name can stay without.
          const first = (before.title === '' && values.title === '' ? undefined : content) ?? delivery ?? schedule
          setProblem(first)
          if (first === undefined) save.mutate()
        }}
      >
        <p className="flex items-center gap-2 font-semibold wrap-anywhere">
          <SourceIcon kind={values.kind} />
          {subscription.resource_name ?? 'Deleted'}
        </p>
        <ContentFields values={values} edit={edit} />
        <DeliveryFields values={values} edit={edit} stored={stored} />
        <ScheduleFields
          values={values}
          zone={zone}
          onChange={(next) => {
            setProblem(undefined)
            setValues(next)
          }}
        />
        {subscription.enabled && <SendNow checked={sendNow} onChange={setSendNow} />}
        <Footer>
          <span role="status" className="min-w-0 flex-1 text-xs text-danger">
            {problem}
          </span>
          <Button onClick={onClose} disabled={save.isPending}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" loading={save.isPending} disabled={!isDirty}>
            Save
          </Button>
        </Footer>
      </Form>
    </Dialog>
  )
}

function SourceIcon({ kind }: { kind: SubscriptionValues['kind'] }) {
  const Icon = kind === 'insight' ? ChartLine : LayoutDashboard
  return <Icon size={18} aria-hidden className="shrink-0 text-accent" />
}

const KINDS = [
  { value: 'insight', label: 'An insight' },
  { value: 'dashboard', label: 'A dashboard' },
] as const

function SourceFields({ values, name, onKind, onSource }: {
  values: SubscriptionValues
  name: string | undefined
  onKind: (kind: SubscriptionValues['kind']) => void
  onSource: (source: Source) => void
}) {
  return (
    <>
      <div role="group" aria-label="What should we send?" className="flex flex-col gap-2">
        <span className="font-medium">What should we send?</span>
        <div className="flex flex-wrap gap-2">
          {KINDS.map(({ value, label }) => (
            <Button key={value} aria-pressed={values.kind === value} variant={values.kind === value ? 'primary' : 'secondary'} onClick={() => onKind(value)}>
              {label}
            </Button>
          ))}
        </div>
      </div>
      <Field label={values.kind === 'insight' ? 'Insight' : 'Dashboard'} name={values.kind}>
        <SourcePicker key={values.kind} kind={values.kind} value={values.source} valueLabel={name} onChange={onSource} />
      </Field>
    </>
  )
}

function ContentFields({ values, edit }: { values: SubscriptionValues; edit: Edit }) {
  return (
    <>
      <TextField
        label="Name"
        name="title"
        maxLength={100}
        hint="It is the subject of the message."
        value={values.title}
        onValueChange={(title) => edit({ title })}
      />
      {values.kind === 'dashboard' && values.source !== null && (
        <InsightsOfDashboard dashboard={values.source} values={values.insights} onChange={(insights) => edit({ insights })} />
      )}
    </>
  )
}

/** Which insights of a dashboard are sent. */
function InsightsOfDashboard({ dashboard, values, onChange }: { dashboard: number; values: string[]; onChange: (values: string[]) => void }) {
  const { team } = useCurrentProject()
  const { data, error, isPending } = useQuery(dashboardQuery(team.id, dashboard))
  const options = (data?.tiles ?? []).flatMap(({ insight }) =>
    insight ? [{ value: String(insight.id), label: insight.name || 'Untitled insight' }] : [],
  )
  return (
    <Field
      label="Insights to include"
      name="dashboard_export_insights"
      hint={`Up to ${MAX_INSIGHTS}. Without a choice, the first ${MAX_INSIGHTS} are sent.`}
      error={values.length > MAX_INSIGHTS ? `Choose at most ${MAX_INSIGHTS}.` : error?.message}
    >
      <MultiCombobox options={options} values={values} onChange={onChange} loading={isPending} placeholder="The first ones" />
    </Field>
  )
}

function SendNow({ checked, onChange }: { checked: boolean; onChange: (checked: boolean) => void }) {
  return (
    <div className="rounded-md border border-line p-3">
      <Switch
        label="Send a test run now"
        hint="Send this report once now so you can confirm the delivery."
        checked={checked}
        onChange={onChange}
      />
    </div>
  )
}

function DeliveryFields({ values, edit, stored }: { values: SubscriptionValues; edit: Edit; stored: StoredWebhook | undefined }) {
  const { organization } = useCurrentProject()
  const members = useQuery(membersQuery(organization.id))
  const cannotMail = useQuery(preflightQuery).data?.email_service_available === false
  const { target } = values
  return (
    <>
      <Field label="Send to" name="target_type">
        <Select options={CHANNELS} value={target} onChange={(next) => edit({ target: next, webhook: stored?.target === next ? stored.host : '' })} />
      </Field>
      {target === 'email' ? (
        <>
          {cannotMail && <Banner tone="warning">This server cannot send e-mail. Choose a chat, or have the e-mail set up.</Banner>}
          <Field label="Recipients" name="target_value" hint="Choose members, or type any address.">
            <MultiCombobox
              allowCustom
              options={(members.data ?? []).map(({ user: { name, email } }) => ({ value: email, label: name || email, description: email }))}
              values={values.recipients}
              // Several can be pasted at once.
              onChange={(next) => edit({ recipients: [...new Set(next.flatMap((one) => one.split(/[\s,;]+/)).filter(Boolean))] })}
              loading={members.isPending}
              placeholder="Enter an email address"
            />
          </Field>
        </>
      ) : (
        <TextField
          label={`${channelLabel(target)} webhook URL`}
          name="target_value"
          autoComplete="off"
          hint={
            target === 'slack'
              ? 'From a Slack app with incoming webhooks. Keep it private: anyone with it can post to the channel. Only its host is shown later.'
              : "In Teams, open the channel's Workflows menu, make a workflow that posts when a webhook request is received, and paste its URL here. Keep it private: anyone with it can post to the channel."
          }
          placeholder="https://"
          value={values.webhook}
          onValueChange={(webhook) => edit({ webhook })}
        />
      )}
      <Field label="Message" name="message" hint="Optional. It stands above the results.">
        <TextArea
          rows={3}
          maxLength={1000}
          placeholder="Message for recipients"
          value={values.message}
          onChange={(event) => edit({ message: event.target.value })}
        />
      </Field>
    </>
  )
}

const POSITIONS = [
  { value: '1', label: 'first' },
  { value: '2', label: 'second' },
  { value: '3', label: 'third' },
  { value: '4', label: 'fourth' },
  { value: '-1', label: 'last' },
]
const DATE = 'date'
const MONTH_DAYS = [...WEEKDAYS.map((day) => ({ value: day, label: capital(day) })), { value: 'day', label: 'day' }, { value: 'weekday', label: 'weekday' }]
const TIMES = Array.from({ length: 48 }, (_, index) => `${String(Math.floor(index / 2)).padStart(2, '0')}:${index % 2 === 0 ? '00' : '30'}`)
const INTERVALS = Array.from({ length: 12 }, (_, index) => String(index + 1))

const withOwn = (values: readonly string[], own: string) =>
  (values.includes(own) || own === '' ? values : [own, ...values]).map((value) => ({ value, label: value }))

function ScheduleFields({ values, onChange, zone }: { values: SubscriptionValues; onChange: (values: SubscriptionValues) => void; zone: string }) {
  const { frequency, interval, days, position } = values
  const edit: Edit = (next) => onChange({ ...values, ...next })
  const isReady = values.time !== '' && values.date !== ''
  const next = isReady ? nextDelivery(toSubscriptionInput(values, zone), zone) : null
  return (
    <div className="flex flex-col gap-3">
      <span className="font-medium">When should we send it?</span>
      <div className="flex flex-wrap items-center gap-2">
        <span>Every</span>
        <Select
          inline
          aria-label="Interval"
          options={withOwn(INTERVALS, String(interval))}
          value={String(interval)}
          onChange={(chosen) => onChange(withFrequency(values, { interval: Number(chosen) }))}
        />
        <Select
          inline
          aria-label="Frequency"
          options={FREQUENCIES.map(({ value, label }) => ({ value, label: interval === 1 ? label : `${label}s` }))}
          value={frequency}
          onChange={(chosen) => onChange(withFrequency(values, { frequency: chosen }))}
        />
        {hasDays(frequency, interval) && (
          <>
            <span>on</span>
            <div role="group" aria-label="Delivery days" className="flex gap-1">
              {WEEKDAYS.map((day) => {
                const isOn = days.includes(day)
                return (
                  <button
                    key={day}
                    type="button"
                    aria-pressed={isOn}
                    title={capital(day)}
                    // Always in the order of the week.
                    onClick={() => edit({ days: WEEKDAYS.filter((one) => (one === day ? !isOn : days.includes(one))) })}
                    className={cx(
                      'flex h-8 min-w-8 items-center justify-center rounded-md border px-1.5 text-xs font-medium',
                      isOn ? 'border-accent bg-accent-soft text-accent' : 'border-control bg-surface text-muted hover:bg-sunken',
                    )}
                  >
                    <span aria-hidden>{capital(day).slice(0, 2)}</span>
                    <span className="sr-only">{capital(day)}</span>
                  </button>
                )
              })}
            </div>
          </>
        )}
        {frequency === 'monthly' && (
          <>
            <span>on the</span>
            <Select
              inline
              aria-label="Which day of the month"
              options={[...POSITIONS, { value: DATE, label: `${Number(values.date.slice(8, 10))}. of the month` }]}
              value={days.length === 0 ? DATE : String(position ?? 1)}
              onChange={(chosen) =>
                edit(chosen === DATE ? { days: [], position: null } : { days: days.length === 0 ? ['monday'] : days, position: Number(chosen) })
              }
            />
            {days.length > 0 && (
              <Select
                inline
                aria-label="Day of the week"
                options={MONTH_DAYS}
                value={dayGroup(days)}
                onChange={(chosen) => edit({ days: chosen === 'day' ? [...WEEKDAYS] : chosen === 'weekday' ? WEEKDAYS.slice(0, 5) : [chosen] })}
              />
            )}
          </>
        )}
        {(frequency === 'yearly' || (frequency === 'monthly' && days.length === 0)) && (
          <>
            <span>from</span>
            <TextField hideLabel label="First date" type="date" required value={values.date} onValueChange={(date) => edit({ date })} />
          </>
        )}
        <span>at</span>
        <Select inline aria-label="Delivery time" options={withOwn(TIMES, values.time)} value={values.time} onChange={(time) => edit({ time })} />
      </div>
      {next && (
        <p>
          Next planned delivery: <strong>approximately {formatDateTime(next, zone)}</strong>
        </p>
      )}
      <p className="text-xs text-muted">Times are in the time zone of the project ({zone}).</p>
    </div>
  )
}

function Review({ values, sendNow, zone }: { values: SubscriptionValues; sendNow: boolean; zone: string }) {
  const input = toSubscriptionInput(values, zone)
  const next = nextDelivery(input, zone)
  const items = [
    { label: 'Name', value: values.title },
    {
      label: 'Sends to',
      value: values.target === 'email' ? values.recipients.join(', ') : `${channelLabel(values.target)} (${hostOf(values.webhook)})`,
    },
    ...(values.message.trim() !== '' ? [{ label: 'Message', value: values.message.trim() }] : []),
    { label: 'Runs', value: describeRecurrence(input, zone) },
    ...(values.kind === 'dashboard'
      ? [{ label: 'Insights', value: values.insights.length === 0 ? `The first ${MAX_INSIGHTS}` : `${plural(values.insights.length, 'insight')} included` }]
      : []),
  ]
  return (
    <>
      <div className="rounded-md border border-line">
        <dl className="divide-y divide-line">
          {items.map(({ label, value }) => (
            <div key={label} className="grid grid-cols-[8rem_1fr] gap-3 px-3 py-2">
              <dt className="text-muted">{label}</dt>
              <dd className="font-medium wrap-anywhere whitespace-pre-line">{value}</dd>
            </div>
          ))}
        </dl>
        <p className="border-t border-line px-3 py-2 text-muted">
          {sendNow
            ? 'We will send a test report now so you can confirm the delivery.'
            : next
              ? `No test report will be sent. The first scheduled report will arrive ${formatDateTime(next, zone)}.`
              : 'No test report will be sent. The subscription will start on its normal schedule.'}
        </p>
      </div>
      {values.kind === 'insight' && values.source !== null && <Preview insight={values.source} />}
    </>
  )
}

/** The insight as it is now. In the message its numbers come as a table. */
function Preview({ insight }: { insight: number }) {
  const { team } = useCurrentProject()
  const stored = useQuery(watchedInsightQuery(team.id, insight))
  const query = stored.data?.query as QueryNode | undefined
  const run = useQueryRun(team.id, query ? { query: innerQuery(query) as QueryNode } : null)
  return (
    <section aria-label="Preview" className="flex flex-col gap-2">
      <h4 className="font-medium">Preview</h4>
      <div className="rounded-md border border-line p-2">
        {stored.error ? (
          <Banner tone="danger">{stored.error.message}</Banner>
        ) : (
          <QueryView run={run}>
            {({ results, columns, types, last_refresh }) =>
              query && (
                <InsightResult
                  query={query}
                  results={results}
                  columns={columns}
                  types={types}
                  computedAt={last_refresh}
                  title={stored.data?.name || 'Preview'}
                  timezone={team.timezone}
                  height={220}
                  toolbar={false}
                />
              )
            }
          </QueryView>
        )}
      </div>
      <p className="text-xs text-muted">The message has the numbers as a table, and a link to this insight.</p>
    </section>
  )
}
