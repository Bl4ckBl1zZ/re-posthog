import { useNavigate } from '@tanstack/react-router'
import { useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useMe } from '@/app/session'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { createAlert } from '@/features/alerts/api'
import { createInsight } from '@/features/sql/api'

import { alertSql, type LogsFilter } from './api'

const WINDOWS = [
  { value: '5', label: '5 minutes' },
  { value: '10', label: '10 minutes' },
  { value: '15', label: '15 minutes' },
  { value: '30', label: '30 minutes' },
  { value: '60', label: '1 hour' },
  { value: '1440', label: '1 day' },
]

/** An alert is on an insight, so this makes both: a query that counts, and the alert on it. */
export function LogsAlertDialog({ filter, onClose }: { filter: LogsFilter; onClose: () => void }) {
  const { team } = useCurrentProject()
  const me = useMe()
  const navigate = useNavigate()
  const [minutes, setMinutes] = useState('5')
  const [rule, setRule] = useState<'upper' | 'lower'>('upper')
  // If the alert is refused, the next try uses the same insight.
  const made = useRef<{ key: string; id: number } | null>(null)
  const save = useMutation({
    mutationFn: async ({ name, limit }: { name: string; limit: string }) => {
      const { query } = await alertSql(team.id, filter, Number(minutes))
      const key = `${name}\n${query}`
      if (made.current?.key !== key) {
        const insight = await createInsight(team.id, {
          name,
          description: 'Made for an alert on logs.',
          query: { kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query } },
        })
        made.current = { key, id: insight.id }
      }
      return createAlert(team.id, {
        insight: made.current.id,
        name,
        subscribed_users: [me.uuid],
        condition: { type: 'absolute_value' },
        threshold: {
          configuration: { type: 'absolute', bounds: { lower: null, upper: null, [rule]: Number(limit) } },
        },
        config: { type: 'HogQLAlertConfig', once: true },
        detector_config: null,
        calculation_interval: Number(minutes) < 15 ? 'real_time' : 'every_15_minutes',
        schedule_start_time: null,
        schedule_restriction: null,
        skip_weekend: false,
        enabled: true,
      })
    },
    onSuccess: ({ id }) => navigate({ to: '/project/$teamId/alerts', params: { teamId: team.id }, search: { alert: id } }),
  })
  return (
    <Dialog open closable={!save.isPending} onOpenChange={(open) => !open && onClose()} title="New alert on logs">
      <Form<{ name: string; limit: string }> onSubmit={save.mutate} error={save.error}>
        <p className="text-muted">
          It counts the logs that match the current filters, without the time range. You get one e-mail when it starts,
          and can add other channels next.
        </p>
        <TextField label="Name" name="name" required autoFocus maxLength={255} />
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
        <TextField label="Logs" name="limit" type="number" min={0} required defaultValue="100" />
        <Field label="In the last">
          <Select options={WINDOWS} value={minutes} onChange={setMinutes} />
        </Field>
        <DialogActions>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Create alert
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
