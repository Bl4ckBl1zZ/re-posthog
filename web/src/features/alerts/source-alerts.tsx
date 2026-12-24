import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { projectPath, request } from '@/api/request'
import { useCurrentProject, useMe, useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import {
  createDestination,
  type Destination,
  type DestinationFilters,
  destinationKeys,
  destinationsQuery,
  type Template,
  templatesQuery,
} from '@/features/destinations/api'
import { findMistakes, InputFields, swapDefaults, toInputs, toTexts } from '@/features/destinations/inputs'

import type { AlertSource } from './alert-button'
import { alertsKey, createAlert, type NewDestination } from './api'
import { NotifyFields } from './notify-fields'

interface SourceAlertsProps {
  source: AlertSource
  filter?: object
  onClose: () => void
}

/** Alerts on things that are no insight. */
export function SourceAlerts({ source, filter = {}, onClose }: SourceAlertsProps) {
  if (source === 'logs') return <LogsAlert filter={filter} onClose={onClose} />
  return <Notifications source={source} filter={filter as Record<string, unknown>} onClose={onClose} />
}

interface Trigger {
  value: string
  label: string
}
const TRIGGERS: Record<Exclude<AlertSource, 'logs'>, Trigger[]> = {
  errors: [
    { value: '$error_tracking_issue_created', label: 'An issue is created' },
    { value: '$error_tracking_issue_reopened', label: 'An issue is reopened' },
    { value: '$error_tracking_issue_spiking', label: 'An issue is spiking' },
  ],
  surveys: [{ value: 'survey sent', label: 'Somebody answers' }],
}

/** Those that need the least to be set up, in the order of the others. */
const CHANNELS = ['slack', 'discord', 'teams', 'email', 'webhook']

const isText = (value: unknown): value is string => typeof value === 'string'

/** What the events of one issue or one survey have in common. */
function conditionOf(source: AlertSource, filter: Record<string, unknown>): NonNullable<DestinationFilters['properties']> {
  const [key, value] = source === 'surveys' ? ['$survey_id', filter.survey] : ['fingerprint', filter.fingerprint]
  return isText(value) ? [{ type: 'event', key, operator: 'exact', value: [value] }] : []
}

/** Whether a destination belongs into the list: it sends one of these events, and not only for another issue or survey. */
export function isAbout({ filters }: Pick<Destination, 'filters'>, triggers: readonly Trigger[], condition: readonly object[]): boolean {
  if (!filters.events?.some(({ id }) => triggers.some(({ value }) => value === id))) return false
  if (condition.length === 0) return true
  const own = filters.properties ?? []
  return own.length === 0 || own.some((one) => JSON.stringify(one) === JSON.stringify(condition[0]))
}

function Notifications({ source, filter, onClose }: { source: Exclude<AlertSource, 'logs'>; filter: Record<string, unknown>; onClose: () => void }) {
  const teamId = useTeamId()
  const [creating, setCreating] = useState(false)
  const destinations = useQuery(destinationsQuery(teamId))
  const templates = useQuery(templatesQuery(teamId))
  const triggers = TRIGGERS[source]
  const condition = conditionOf(source, filter)
  const found = destinations.data?.filter((one) => isAbout(one, triggers, condition))
  const choices = CHANNELS.flatMap((id) => templates.data?.find((template) => template.id === id) ?? [])
  const error = destinations.error ?? templates.error
  if (creating && choices.length > 0) {
    return <NewNotification triggers={triggers} condition={condition} templates={choices} onClose={() => setCreating(false)} />
  }
  return (
    <Dialog
      open
      onOpenChange={(next) => !next && onClose()}
      title={source === 'errors' ? 'Alerts on errors' : 'Notifications of this survey'}
      description={source === 'errors' ? 'Tell people when something happens to an issue.' : 'Tell people when somebody answers.'}
    >
      <div className="flex flex-col gap-3">
        {error && !(destinations.data && templates.data) ? (
          <ErrorState error={error} onRetry={() => void Promise.all([destinations.refetch(), templates.refetch()])} />
        ) : !found ? (
          <LoadingState />
        ) : found.length === 0 ? (
          <p className="py-6 text-center text-muted">Nobody is told yet.</p>
        ) : (
          <ul aria-label="Notifications" className="divide-y divide-line rounded-md border border-line">
            {found.map((one) => (
              <li key={one.id} className="flex items-center gap-3 px-3 py-2">
                <div className="min-w-0 flex-1">
                  <Link
                    to="/project/$teamId/destinations/$destinationId"
                    params={{ teamId, destinationId: one.id }}
                    search={{ tab: undefined, status: undefined }}
                    className="font-medium wrap-anywhere hover:underline"
                  >
                    {one.name}
                  </Link>
                  <p className="text-xs text-muted">
                    {triggers
                      .filter(({ value }) => one.filters.events?.some(({ id }) => id === value))
                      .map(({ label }) => label)
                      .join(', ')}
                  </p>
                </div>
                {one.enabled ? <Badge tone="success">Active</Badge> : <Badge>Paused</Badge>}
              </li>
            ))}
          </ul>
        )}
        <DialogActions>
          <Button onClick={onClose}>Close</Button>
          <Button variant="primary" disabled={choices.length === 0} onClick={() => setCreating(true)}>
            New notification
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

interface NewNotificationProps {
  triggers: readonly Trigger[]
  condition: NonNullable<DestinationFilters['properties']>
  templates: Template[]
  onClose: () => void
}

function NewNotification({ triggers, condition, templates, onClose }: NewNotificationProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const areIssues = triggers.length > 1
  const textsOf = ({ inputs }: Template) => swapDefaults(inputs, toTexts(inputs, null), areIssues)
  const [trigger, setTrigger] = useState(triggers[0]!.value)
  const [template, setTemplate] = useState(templates[0]!)
  const [texts, setTexts] = useState(() => textsOf(templates[0]!))
  const [showMistakes, setShowMistakes] = useState(false)
  // The long ones have good defaults, and can be changed later with everything else.
  const fields = template.inputs.filter(({ required }) => required)
  const mistakes = findMistakes(template.inputs, texts)
  const what = triggers.find(({ value }) => value === trigger)?.label ?? trigger
  const save = useMutation({
    mutationFn: () =>
      createDestination(teamId, {
        name: `${what}: ${template.name}`,
        description: '',
        template_id: template.id,
        inputs: toInputs(template.inputs, texts, null),
        filters: { events: [{ id: trigger, name: trigger, type: 'events' }], ...(condition.length > 0 && { properties: condition }) },
        masking: null,
        enabled: true,
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: destinationKeys(teamId) })
      toast.success('Notification created')
      onClose()
    },
  })
  return (
    <Dialog open sticky closable={!save.isPending} onOpenChange={(next) => !next && onClose()} title="New notification">
      <Form<object>
        error={save.error}
        onSubmit={() => {
          const isWrong = Object.keys(mistakes).length > 0
          setShowMistakes(isWrong)
          if (!isWrong) save.mutate()
        }}
      >
        <Field label="Tell when">
          <Select options={triggers} value={trigger} onChange={setTrigger} disabled={triggers.length === 1} />
        </Field>
        <Field label="Send to">
          <Select
            options={templates.map(({ id, name, description }) => ({ value: id, label: name, description }))}
            value={template.id}
            onChange={(id) => {
              const next = templates.find((one) => one.id === id)
              if (!next) return
              setTemplate(next)
              setTexts(textsOf(next))
              setShowMistakes(false)
            }}
          />
        </Field>
        <InputFields
          fields={fields}
          texts={texts}
          saved={null}
          mistakes={showMistakes ? mistakes : {}}
          onChange={(key, text) => setTexts((before) => ({ ...before, [key]: text }))}
        />
        <DialogActions>
          <Button onClick={onClose} disabled={save.isPending}>
            Back
          </Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Create notification
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

const WINDOWS = [
  { value: '5', label: '5 minutes' },
  { value: '10', label: '10 minutes' },
  { value: '15', label: '15 minutes' },
  { value: '30', label: '30 minutes' },
  { value: '60', label: '1 hour' },
  { value: '1440', label: '1 day' },
]

/** An alert is on an insight, so this makes both: a query that counts the logs, and the alert on it. */
function LogsAlert({ filter, onClose }: { filter: object; onClose: () => void }) {
  const { team } = useCurrentProject()
  const me = useMe()
  const client = useQueryClient()
  const [name, setName] = useState('')
  const [limit, setLimit] = useState('100')
  const [minutes, setMinutes] = useState('5')
  const [rule, setRule] = useState<'upper' | 'lower'>('upper')
  const [people, setPeople] = useState([me.uuid])
  const [targets, setTargets] = useState<NewDestination[]>([])
  // If the alert is refused, the next try uses the same insight.
  const made = useRef<{ key: string; id: number } | null>(null)
  const save = useMutation({
    mutationFn: async () => {
      const body = { query: { ...filter, windowMinutes: Number(minutes) } }
      const { query } = await request<{ query: string }>('POST', projectPath(team.id, 'logs/alert_query/'), { body })
      const key = `${name}\n${query}`
      if (made.current?.key !== key) {
        const insight = await request<{ id: number }>('POST', projectPath(team.id, 'insights/'), {
          body: {
            name,
            description: 'Made for an alert on logs.',
            query: { kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query } },
            saved: true,
          },
        })
        made.current = { key, id: insight.id }
      }
      return createAlert(team.id, {
        insight: made.current.id,
        name,
        subscribed_users: people,
        condition: { type: 'absolute_value' },
        threshold: { configuration: { type: 'absolute', bounds: { lower: null, upper: null, [rule]: Number(limit) } } },
        // One message when it begins, and one when it is over.
        config: { type: 'HogQLAlertConfig', once: true, notify_on_end: true },
        detector_config: null,
        calculation_interval: Number(minutes) < 15 ? 'real_time' : 'every_15_minutes',
        schedule_start_time: null,
        schedule_restriction: null,
        skip_weekend: false,
        enabled: true,
        ...(targets.length > 0 && { destinations: targets }),
      })
    },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: alertsKey(team.id) })
      toast.success('Alert created')
      onClose()
    },
  })
  return (
    <Dialog
      open
      sticky
      closable={!save.isPending}
      onOpenChange={(next) => !next && onClose()}
      title="New alert"
      description="It counts the logs that match the current filters, without the time range."
    >
      <Form<object> onSubmit={() => save.mutate()} error={save.error}>
        <TextField label="Name" name="name" required autoFocus maxLength={255} value={name} onValueChange={setName} />
        <div className="grid gap-4 sm:grid-cols-3">
          <Field label="Fires when there are">
            <Select
              options={[
                { value: 'upper', label: 'More than' },
                { value: 'lower', label: 'Fewer than' },
              ]}
              value={rule}
              onChange={setRule}
            />
          </Field>
          <TextField label="Logs" name="limit" type="number" min={0} required value={limit} onValueChange={setLimit} />
          <Field label="In the last">
            <Select options={WINDOWS} value={minutes} onChange={setMinutes} />
          </Field>
        </div>
        <NotifyFields alert={null} people={people} onPeople={setPeople} targets={targets} onTargets={setTargets} />
        <DialogActions>
          <Button onClick={onClose} disabled={save.isPending}>
            Close
          </Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Create alert
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
