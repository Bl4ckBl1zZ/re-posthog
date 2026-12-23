import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useMe } from '@/app/session'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { membersQuery } from '@/features/settings/api'

import { type Alert, createAlert, INTERVALS, type Source, updateAlert } from './api'
import { SourcePicker } from './source-picker'
import { type AlertValues, difference, type InsightKind, kindOf, kindOfConfig, toInput, toValues } from './values'

const RULES = [
  { value: 'absolute_value', label: 'The value is outside of limits' },
  { value: 'relative_increase', label: 'It rose by more than' },
  { value: 'relative_decrease', label: 'It fell by more than' },
  { value: 'unusual', label: 'The value is unusual', description: 'Compared with those before it' },
] as const

const DETECTORS = [
  { value: 'zscore', label: 'Distance from the average' },
  { value: 'mad', label: 'Distance from the median', description: 'For data with single peaks' },
  { value: 'iqr', label: 'Outside of the usual range' },
] as const

const ROWS = [
  { value: 'last_row', label: 'The last row' },
  { value: 'first_row', label: 'The first row' },
  { value: 'any_row', label: 'Any row' },
] as const

interface AlertDialogProps {
  /** The one to change, or null for a new one. */
  alert: Alert | null
  /** The insight that a new one is for. */
  source?: Source
  onClose: () => void
  onSaved: (alert: Alert) => void
}

export function AlertDialog({ alert, source, onClose, onSaved }: AlertDialogProps) {
  const { team, organization } = useCurrentProject()
  const me = useMe()
  const members = useQuery(membersQuery(organization.id))
  const [before] = useState(() => toValues(alert, me.uuid))
  const [values, setValues] = useState(() => (source ? { ...before, insight: source.id } : before))
  const [kind, setKind] = useState<InsightKind | null>(() => (source ? kindOf(source.query) : kindOfConfig(alert?.config?.type)))
  const edit = (next: Partial<AlertValues>) => setValues((now) => ({ ...now, ...next }))
  const save = useMutation({
    mutationFn: () => {
      const input = toInput(values, kind, alert)
      if (!alert) return createAlert(team.id, { ...input, enabled: true })
      return updateAlert(team.id, alert.id, difference(input, toInput(before, kindOfConfig(alert.config?.type), alert)))
    },
    onSuccess: onSaved,
  })
  // Someone who has left is still in the list, and can be taken out.
  const people = [
    ...(members.data ?? []).map(({ user }) => user),
    ...(alert?.subscribed_users ?? []).map(({ uuid, first_name, email }) => ({ uuid, name: first_name, email })),
  ].filter((person, index, all) => all.findIndex(({ uuid }) => uuid === person.uuid) === index)
  const isChange = values.rule === 'relative_increase' || values.rule === 'relative_decrease'

  return (
    <Dialog
      open
      sticky
      size="lg"
      closable={!save.isPending}
      onOpenChange={(open) => !open && onClose()}
      title={alert ? 'Change alert' : 'New alert'}
    >
      <Form<object> onSubmit={() => save.mutate()} error={save.error}>
        <TextField label="Name" name="name" required maxLength={255} value={values.name} onValueChange={(name) => edit({ name })} />
        <Field label="Insight" name="insight" hint="Trends, funnels and SQL insights can be watched.">
          <SourcePicker
            kind="insight"
            value={values.insight}
            valueLabel={alert?.insight_display_name ?? (source && (source.name || 'Untitled insight'))}
            onChange={(source) => {
              edit({ insight: source.id })
              setKind(kindOf(source.query))
            }}
          />
        </Field>
        <Field label="Fires when" name="condition">
          <Select options={RULES} value={values.rule} onChange={(rule) => edit({ rule })} />
        </Field>
        {values.rule === 'unusual' ? (
          <div className="grid gap-4 sm:grid-cols-3">
            <Field label="Method" name="detector_config">
              <Select options={DETECTORS} value={values.detector} onChange={(detector) => edit({ detector })} />
            </Field>
            <TextField
              label="Values to compare with"
              type="number"
              min={5}
              max={365}
              required
              value={values.window}
              onValueChange={(window) => edit({ window })}
            />
            <TextField
              label="Score to fire at"
              type="number"
              min={0}
              max={1}
              step="any"
              required
              hint="0 to 1. Higher fires less."
              value={values.sensitivity}
              onValueChange={(sensitivity) => edit({ sensitivity })}
            />
          </div>
        ) : isChange ? (
          <div className="grid grid-cols-2 gap-4">
            <TextField
              label="More than"
              name="threshold"
              type="number"
              step="any"
              required
              value={values.upper}
              onValueChange={(upper) => edit({ upper })}
            />
            <Field label="Measured in">
              <Select
                options={[
                  { value: 'percent', label: 'Percent' },
                  { value: 'number', label: 'Number' },
                ]}
                value={values.percent ? 'percent' : 'number'}
                onChange={(unit) => edit({ percent: unit === 'percent' })}
              />
            </Field>
          </div>
        ) : (
          <div className="grid grid-cols-2 gap-4">
            <TextField
              label="Below"
              type="number"
              step="any"
              value={values.lower}
              onValueChange={(lower) => edit({ lower })}
            />
            <TextField
              label="Above"
              name="threshold"
              type="number"
              step="any"
              value={values.upper}
              onValueChange={(upper) => edit({ upper })}
            />
          </div>
        )}
        {kind === 'TrendsQuery' && (
          <>
            <TextField
              label="Series"
              name="config"
              type="number"
              min={1}
              required
              hint="1 is the first one. With a breakdown, all values are watched."
              value={values.series}
              onValueChange={(series) => edit({ series })}
            />
            <Switch
              label="Check the current period too"
              hint="It is not over yet, so this only works with an upper limit."
              checked={values.ongoing}
              onChange={(ongoing) => edit({ ongoing })}
            />
          </>
        )}
        {kind === 'HogQLQuery' && (
          <div className="grid gap-4 sm:grid-cols-2">
            <TextField
              label="Column"
              name="config"
              hint="Needed if more than one column has numbers."
              value={values.column}
              onValueChange={(column) => edit({ column })}
            />
            <Field label="Row">
              <Select
                options={ROWS}
                value={values.rows as (typeof ROWS)[number]['value']}
                onChange={(rows) => edit({ rows })}
              />
            </Field>
          </div>
        )}
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Checked" name="calculation_interval">
            <Select options={INTERVALS} value={values.interval} onChange={(interval) => edit({ interval })} />
          </Field>
          <TextField
            label="Starting at"
            name="schedule_start_time"
            type="time"
            hint={`Optional, in ${team.timezone}.`}
            value={values.time}
            onValueChange={(time) => edit({ time })}
          />
          <TextField
            label="Quiet from"
            name="schedule_restriction"
            type="time"
            hint="No checks at this time of the day."
            required={values.quietTo !== ''}
            value={values.quietFrom}
            onValueChange={(quietFrom) => edit({ quietFrom })}
          />
          <TextField
            label="Quiet until"
            type="time"
            required={values.quietFrom !== ''}
            value={values.quietTo}
            onValueChange={(quietTo) => edit({ quietTo })}
          />
        </div>
        {kind && (
          <Switch
            label="Tell only once"
            hint="Else every check that fires sends a message. The next one comes when it fires again after it has ended."
            checked={values.once}
            onChange={(once) => edit({ once })}
          />
        )}
        <Switch label="Not on weekends" checked={values.skipWeekend} onChange={(skipWeekend) => edit({ skipWeekend })} />
        <Field label="Send e-mail to" name="subscribed_users" hint="Slack and other chats can be added after saving.">
          <MultiCombobox
            options={people.map(({ uuid, name, email }) => ({ value: uuid, label: name || email, description: email }))}
            values={values.people}
            onChange={(next) => edit({ people: next })}
            loading={members.isPending}
            placeholder="Nobody"
          />
        </Field>
        <DialogActions>
          <Button onClick={onClose} disabled={save.isPending}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" loading={save.isPending} disabled={values.insight === null}>
            {alert ? 'Save' : 'Create alert'}
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
