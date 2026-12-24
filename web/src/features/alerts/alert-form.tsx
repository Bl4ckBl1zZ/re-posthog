import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type QueryNode, type QueryRun, useQueryRun } from '@/api/query'
import { useCurrentProject, useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ConfirmDialog, Dialog } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Menu, MenuItem } from '@/components/menu'
import { MovedNote } from '@/components/moved-note'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { Tabs } from '@/components/tabs'
import { toast } from '@/components/toast'
import { LossBanner } from '@/features/insights/loss'
import { formatDateTime } from '@/lib/format'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import { AlertHistory } from './alert-history'
import {
  addDestination,
  type Alert,
  alertQuery,
  alertsKey,
  createAlert,
  deleteAlert,
  type NewDestination,
  type Source,
  testAlert,
  updateAlert,
  watchedInsightQuery,
} from './api'
import { factsOf, innerQuery, type InsightFacts, whyNoAlerts } from './insight-facts'
import { MonitorFields } from './monitor-fields'
import { NotifyFields } from './notify-fields'
import { AlertPreview } from './preview-view'
import { ScheduleFields } from './schedule-fields'
import { SimulationView } from './simulation'
import { inMinutes, SNOOZES } from './snooze'
import { SourcePicker } from './source-picker'
import { StateBadge } from './status'
import { describeAlert } from './summary'
import { type SummaryPart, SummaryView } from './summary-view'
import { type AlertValues, difference, monitorProblem, quietProblem, toInput, toValues } from './values'
import { Footer, Steps } from './wizard'

interface AlertDialogProps {
  /** The one to change, or null for a new one. */
  alert: Alert | null
  /** The insight that a new one is for. Without it, people choose one. */
  source?: Source | undefined
  onClose: () => void
  onSaved: (alert: Alert) => void
  onDeleted?: (() => void) | undefined
}

/** Makes an alert step by step, or shows one with everything that it can do. */
export function AlertDialog({ alert, source, onClose, onSaved, onDeleted }: AlertDialogProps) {
  if (!alert) return <NewAlert source={source ?? null} onClose={onClose} onSaved={onSaved} />
  return <LoadedAlert alert={alert} onClose={onClose} onSaved={onSaved} onDeleted={onDeleted} />
}

/** The insight as it is now, for the preview and the names of its columns. */
function useWatched(source: Source | null): { facts: InsightFacts | null; run: QueryRun } {
  const { team } = useCurrentProject()
  const facts = source ? factsOf(source.query) : null
  const run = useQueryRun(team.id, source && facts?.kind ? { query: innerQuery(source.query) as QueryNode } : null)
  return { facts, run }
}

const EMPTY_FACTS = factsOf(null)

const describe = (values: AlertValues, facts: InsightFacts, destinations: number) =>
  describeAlert(toInput(values, facts, null), values.people.length, destinations)

const STEPS = [
  { value: 'monitor', label: 'Monitor', description: 'Pick what this alert watches and when it should fire.' },
  { value: 'schedule', label: 'Schedule', description: 'How often this alert runs.' },
  { value: 'notify', label: 'Notify', description: 'Who gets told when this alert fires.' },
  { value: 'review', label: 'Review', description: 'Confirm what this alert will do, then create it.' },
] as const
type Step = (typeof STEPS)[number]['value']
const partOf = (step: string): SummaryPart | undefined =>
  step === 'monitor' || step === 'schedule' || step === 'notify' ? step : undefined

function NewAlert({ source: given, onClose, onSaved }: { source: Source | null; onClose: () => void; onSaved: (alert: Alert) => void }) {
  const { team } = useCurrentProject()
  const me = useMe()
  const [source, setSource] = useState(given)
  const { facts, run } = useWatched(source)
  const [values, setValues] = useState(() => ({ ...toValues(null, me.uuid), insight: given?.id ?? null }))
  const [step, setStep] = useState<Step>('monitor')
  const [showsProblem, setShowsProblem] = useState(false)
  const edit = (next: Partial<AlertValues>) => setValues((now) => ({ ...now, ...next }))
  const save = useMutation({
    mutationFn: () =>
      createAlert(team.id, {
        ...toInput(values, facts ?? EMPTY_FACTS, null),
        ...(values.targets.length > 0 && { destinations: values.targets }),
      }),
    onSuccess: onSaved,
  })
  const index = STEPS.findIndex(({ value }) => value === step)
  const current = STEPS[index]!
  const problems: Record<Step, string | undefined> = {
    monitor: source && facts?.kind === null ? whyNoAlerts(source.query) : monitorProblem(values, facts),
    schedule: quietProblem(values.quiet)?.message,
    notify: undefined,
    review: undefined,
  }
  /** The first step on the way that is not finished. */
  const blocked = (target: number) => STEPS.slice(0, target).find(({ value }) => problems[value] !== undefined)
  const goTo = (target: number) => {
    const stop = target > index ? blocked(target) : undefined
    setShowsProblem(stop !== undefined)
    setStep(stop?.value ?? STEPS[target]!.value)
  }
  const problem = problems[step]
  return (
    <Dialog open sticky size="lg" closable={!save.isPending} onOpenChange={(next) => !next && onClose()} title="New alert">
      <Form<object>
        error={save.error}
        onSubmit={() => {
          if (step === 'review') save.mutate()
          else goTo(index + 1)
        }}
      >
        <Steps steps={STEPS} current={index} canOpen={(at) => at < index || blocked(at) === undefined} onOpen={goTo} />
        <p className="text-muted">{current.description}</p>
        {step === 'monitor' && (
          <>
            <TextField
              label="Name"
              name="name"
              autoFocus
              required
              maxLength={255}
              placeholder="Name of the alert"
              value={values.name}
              onValueChange={(name) => edit({ name })}
            />
            {!given && (
              <Field label="Insight" name="insight" hint="Trends, funnels and SQL insights can be watched.">
                <SourcePicker
                  kind="insight"
                  value={values.insight}
                  valueLabel={source ? source.name || 'Untitled insight' : undefined}
                  onChange={(next) => {
                    setSource(next)
                    // What was chosen of the other insight means nothing here.
                    const { series, step: conversion, column, labelColumn, rows, mode, condition } = toValues(null, me.uuid)
                    edit({ insight: next.id, series, step: conversion, column, labelColumn, rows, mode, condition })
                  }}
                />
              </Field>
            )}
            {source && facts?.kind === null && <Banner tone="warning">{whyNoAlerts(source.query)}</Banner>}
            {source && facts?.kind && <Monitor values={values} facts={facts} run={run} edit={edit} insight={source.id} />}
          </>
        )}
        {step === 'schedule' && <ScheduleFields alert={null} values={values} facts={facts ?? EMPTY_FACTS} edit={edit} isUnchanged={false} />}
        {step === 'notify' && (
          <NotifyFields
            alert={null}
            people={values.people}
            onPeople={(people) => edit({ people })}
            targets={values.targets}
            onTargets={(targets) => edit({ targets })}
          />
        )}
        {step === 'review' && (
          <>
            <SummaryView
              summary={describe(values, facts ?? EMPTY_FACTS, values.targets.length)}
              header={<span className="font-medium wrap-anywhere">{values.name}</span>}
              footer={source && `On ${source.name || 'Untitled insight'}`}
            />
            {facts?.kind && <AlertPreview run={run} values={values} facts={facts} />}
            {values.people.length === 0 && values.targets.length === 0 && (
              <Banner tone="warning">Nobody is told when it fires. It only shows in the list of alerts.</Banner>
            )}
          </>
        )}
        <Footer>
          <Button onClick={() => (index === 0 ? onClose() : setStep(STEPS[index - 1]!.value))} disabled={save.isPending}>
            {index === 0 ? 'Close' : 'Back'}
          </Button>
          <span role="status" className="min-w-0 flex-1 text-right text-xs text-danger">
            {showsProblem && problem}
          </span>
          <Button type="submit" variant="primary" loading={save.isPending}>
            {step === 'review' ? 'Create alert' : 'Continue'}
          </Button>
        </Footer>
      </Form>
    </Dialog>
  )
}

function Monitor({ values, facts, run, edit, insight }: {
  values: AlertValues
  facts: InsightFacts
  run: QueryRun
  edit: (next: Partial<AlertValues>) => void
  insight: number
}) {
  return (
    <>
      <AlertPreview run={run} values={values} facts={facts} />
      <MonitorFields values={values} facts={facts} run={run} edit={edit} />
      {values.mode === 'detector' && <SimulationView values={values} insight={insight} />}
    </>
  )
}

/** What the insight is decides what the form shows, so it comes first. */
function LoadedAlert({ alert: given, ...props }: Omit<AlertDialogProps, 'alert' | 'source'> & { alert: Alert }) {
  const { team } = useCurrentProject()
  const insight = useQuery(watchedInsightQuery(team.id, given.insight.id))
  const { data: alert = given } = useQuery(alertQuery(team.id, given.id))
  const [guard, setGuard] = useState<Guard>({ sticky: false, closable: true })
  return (
    // One dialog for both. A second one would come in again when the insight is there.
    <Dialog open {...guard} size="lg" onOpenChange={(next) => !next && props.onClose()} title="Edit alert">
      {insight.data ? (
        <EditAlert {...props} alert={alert} source={insight.data} onGuard={setGuard} />
      ) : insight.error ? (
        <ErrorState error={insight.error} onRetry={() => void insight.refetch()} />
      ) : (
        <LoadingState />
      )}
    </Dialog>
  )
}

/** What the dialog must know of the form in it. */
interface Guard {
  sticky: boolean
  closable: boolean
}
interface EditAlertProps extends Omit<AlertDialogProps, 'alert' | 'source' | 'onClose'> {
  alert: Alert
  source: Source & { short_id: string }
  onGuard: (guard: Guard) => void
}

type EditTab = SummaryPart | 'history'

function EditAlert({ alert, source, onGuard, onSaved, onDeleted }: EditAlertProps) {
  const { team } = useCurrentProject()
  const me = useMe()
  const client = useQueryClient()
  const { facts: known, run } = useWatched(source)
  const facts = known ?? EMPTY_FACTS
  const [before, setBefore] = useState(() => toValues(alert, me.uuid, facts.steps.length))
  const [values, setValues] = useState(before)
  const [tab, setTab] = useState<EditTab>('monitor')
  const [problem, setProblem] = useState<string>()
  const [deleting, setDeleting] = useState(false)
  const edit = (next: Partial<AlertValues>) => {
    setProblem(undefined)
    setValues((now) => ({ ...now, ...next }))
  }
  const refresh = () => client.invalidateQueries({ queryKey: alertsKey(team.id) })
  const changes = difference(toInput(values, facts, alert), toInput(before, facts, alert))
  const isDirty = Object.keys(changes).length > 0 || values.targets.length > 0
  const isTimed = (['interval', 'time', 'quiet', 'skipWeekend'] as const).every(
    (key) => JSON.stringify(values[key]) === JSON.stringify(before[key]),
  )
  const save = useMutation({
    mutationFn: async () => {
      const saved = Object.keys(changes).length > 0 ? await updateAlert(team.id, alert.id, changes) : alert
      setBefore({ ...values, targets: [] })
      let left: NewDestination[] = values.targets
      for (const target of values.targets) {
        await addDestination(team.id, alert.id, target)
        // If the next one is refused, this one is not added again.
        left = left.slice(1)
        setValues((now) => ({ ...now, targets: left }))
      }
      return saved
    },
    onSuccess: onSaved,
  })
  const isSaving = save.isPending
  useEffect(() => onGuard({ sticky: isDirty, closable: !isSaving }), [onGuard, isDirty, isSaving])
  /** For what applies at once. */
  const change = useMutation({
    mutationFn: (body: Parameters<typeof updateAlert>[2]) => updateAlert(team.id, alert.id, body),
    onSuccess: ({ enabled }) => {
      setBefore((now) => ({ ...now, enabled }))
      setValues((now) => ({ ...now, enabled }))
      return refresh()
    },
    onError: (error) => void toast.error(error.message),
  })
  const test = useMutation({
    mutationFn: () => testAlert(team.id, alert.id),
    onSuccess: ({ failed_delivery_channels }) => {
      if (failed_delivery_channels.length > 0) toast.error('This server cannot send e-mail. The chats get a test.')
      else toast.success('A test is on its way')
    },
    onError: (error) => void toast.error(error.message),
  })
  const remove = useMutation({
    mutationFn: () => deleteAlert(team.id, alert),
    onSuccess: () => {
      void refresh()
      toast.success('Alert deleted')
      onDeleted?.()
    },
  })
  const summary = describe(values, facts, alert.destination_count + values.targets.length)
  const tabs = [
    {
      value: 'monitor' as const,
      label: 'Monitor',
      content: (
        <div className="flex flex-col gap-4">
          <TextField label="Name" name="name" maxLength={255} value={values.name} onValueChange={(name) => edit({ name })} />
          {facts.kind ? (
            <Monitor values={values} facts={facts} run={run} edit={edit} insight={source.id} />
          ) : (
            <Banner tone="warning">{whyNoAlerts(source.query)}</Banner>
          )}
        </div>
      ),
    },
    {
      value: 'schedule' as const,
      label: 'Schedule',
      content: <ScheduleFields alert={alert} values={values} facts={facts} edit={edit} isUnchanged={isTimed} />,
    },
    {
      value: 'notify' as const,
      label: 'Notify',
      content: (
        <NotifyFields
          alert={alert}
          people={values.people}
          onPeople={(people) => edit({ people })}
          targets={values.targets}
          onTargets={(targets) => edit({ targets })}
        />
      ),
    },
    { value: 'history' as const, label: 'History', content: <AlertHistory id={alert.id} /> },
  ]
  return (
    <>
      <Form<object>
        error={save.error}
        onSubmit={() => {
          const monitor = monitorProblem(values, facts)
          const quiet = quietProblem(values.quiet)?.message
          setProblem(monitor ?? quiet)
          if (monitor !== undefined) setTab('monitor')
          else if (quiet !== undefined) setTab('schedule')
          else save.mutate()
        }}
      >
        {alert.moved_note !== null && (
          <MovedNote note={alert.moved_note} start={() => change.mutate({ enabled: true })} pending={change.isPending} />
        )}
        <SummaryView
          summary={summary}
          active={tab === 'history' ? undefined : partOf(tab)}
          header={
            <span className="flex items-center justify-between gap-3">
              <span className="min-w-0 truncate font-medium">{values.name || 'Untitled alert'}</span>
              <span className="flex shrink-0 items-center gap-2">
                {alert.state === 'Snoozed' && alert.snoozed_until && (
                  <span className="text-xs text-muted">until {formatDateTime(alert.snoozed_until, team.timezone)}</span>
                )}
                <StateBadge state={alert.state} enabled={alert.enabled} />
              </span>
            </span>
          }
          footer={
            <>
              On{' '}
              <Link to="/project/$teamId/insights/$shortId" params={{ teamId: team.id, shortId: source.short_id }} className="text-accent hover:underline">
                {alert.insight_display_name}
              </Link>
            </>
          }
        />
        <LossBanner loss={alert.insight.import_loss} />
        <Tabs label="Parts of the alert" value={tab} onChange={setTab} tabs={tabs} />
        <Footer>
          <Button variant="danger" onClick={() => setDeleting(true)}>
            Delete alert
          </Button>
          {alert.enabled && <Snooze alert={alert} pending={change.isPending} onSnooze={(until) => change.mutate({ snoozed_until: until })} />}
          <Button loading={test.isPending} disabled={isDirty} title={isDirty ? 'Save your changes first' : undefined} onClick={() => test.mutate()}>
            Test delivery
          </Button>
          <span role="status" className="min-w-0 flex-1 text-right text-xs text-danger">
            {problem}
          </span>
          <Switch label="Enabled" checked={values.enabled} onChange={(enabled) => edit({ enabled })} />
          <Button type="submit" variant="primary" loading={save.isPending} disabled={!isDirty}>
            Save
          </Button>
        </Footer>
      </Form>
      <ConfirmDialog
        open={deleting}
        onOpenChange={setDeleting}
        title={`Delete ${alert.name || 'alert'}?`}
        confirmLabel="Delete alert"
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
        error={remove.error}
      >
        Its history is lost as well. This cannot be undone.
      </ConfirmDialog>
    </>
  )
}

function Snooze({ alert, pending, onSnooze }: { alert: Alert; pending: boolean; onSnooze: (until: string | null) => void }) {
  const { team } = useCurrentProject()
  const [custom, setCustom] = useState<string | null>(null)
  if (alert.state === 'Snoozed') {
    return (
      <Button loading={pending} onClick={() => onSnooze(null)}>
        Clear snooze
      </Button>
    )
  }
  return (
    <>
      <Menu trigger={<Button loading={pending}>Snooze</Button>}>
        <MenuItem onSelect={() => onSnooze(inMinutes(30))}>30 minutes</MenuItem>
        {SNOOZES.map(({ value, label }) => (
          <MenuItem key={value} onSelect={() => onSnooze(value)}>
            {label}
          </MenuItem>
        ))}
        <MenuItem onSelect={() => setCustom(toLocalInput(inMinutes(60), team.timezone))}>Until a time…</MenuItem>
      </Menu>
      {custom !== null && (
        <Dialog open size="sm" onOpenChange={(next) => !next && setCustom(null)} title="Snooze until">
          <div className="flex flex-col gap-4">
            <TextField
              label="Time"
              type="datetime-local"
              hint={`In the time zone of the project (${team.timezone}).`}
              value={custom}
              onValueChange={setCustom}
            />
            <div className="flex justify-end gap-2">
              <Button onClick={() => setCustom(null)}>Cancel</Button>
              <Button
                variant="primary"
                disabled={custom === ''}
                onClick={() => {
                  onSnooze(fromLocalInput(custom, team.timezone).toISOString())
                  setCustom(null)
                }}
              >
                Snooze
              </Button>
            </div>
          </div>
        </Dialog>
      )}
    </>
  )
}
