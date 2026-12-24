import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { Check } from 'lucide-react'
import { useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useMe } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { toast } from '@/components/toast'
import { addDestination, alertsKey } from '@/features/alerts/api'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

import { AddDestination, ConfigureFields, DestinationList, labelOfDestination, type NewDestination, NotifyFields, TriggerFields } from './alert-fields'
import type { LogsFilter } from './api'
import { describe } from './filter-list'
import { describeTrigger, type Draft, problemOf, toDraft, toLogsAlert } from './log-alerts'
import { saveAlert } from './save-alert'

const STEPS = ['Configure', 'Set trigger', 'Notify', 'Review'] as const
const NO_FILTER = {}

/** A new alert in four steps. `filter` is that of the list, where it was opened from there. */
export function AlertWizard({ filter = NO_FILTER, onClose }: { filter?: Partial<LogsFilter>; onClose: () => void }) {
  const { team } = useCurrentProject()
  const me = useMe()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [step, setStep] = useState(0)
  const [draft, setDraft] = useState(() => toDraft(null, filter, me.uuid))
  const [destinations, setDestinations] = useState<NewDestination[]>([])
  const made = useRef<{ key: string; id: number }[]>([])
  const onChange = (next: Partial<Draft>) => setDraft((before) => ({ ...before, ...next }))
  const save = useMutation({
    mutationFn: async () => {
      const alert = await saveAlert(team.id, draft, null, made.current)
      // The alert is there already, so a wrong address must not make it look as if it were not.
      const results = await Promise.allSettled(destinations.map((one) => addDestination(team.id, alert.id, one)))
      return { alert, failed: destinations.filter((_, index) => results[index]?.status === 'rejected') }
    },
    onSuccess: ({ alert, failed }) => {
      void queryClient.invalidateQueries({ queryKey: alertsKey(team.id) })
      if (failed.length > 0) toast.error('The alert was made, but not all chats could be added', failed.map(({ type }) => labelOfDestination(type)).join(', '))
      else toast.success('Alert created')
      onClose()
      void navigate({ to: '/project/$teamId/logs/alerts/$alertId', params: { teamId: team.id, alertId: alert.id }, ignoreBlocker: true })
    },
  })
  const problems = [draft.name.trim() === '' ? 'Give it a name.' : null, problemOf(draft), null, null]
  const problem = problems[step] ?? null
  const reachable = (index: number) => problems.slice(0, index).every((one) => one === null)
  return (
    <Dialog open sticky size="lg" closable={!save.isPending} onOpenChange={(open) => !open && onClose()} title="New alert">
      <div className="flex flex-col gap-5">
        <ol aria-label="Steps" className="flex flex-wrap gap-1">
          {STEPS.map((label, index) => (
            <li key={label} className="flex-1">
              <button
                type="button"
                aria-current={index === step ? 'step' : undefined}
                disabled={!reachable(index)}
                onClick={() => setStep(index)}
                className={cx(
                  'flex w-full items-center gap-2 border-b-2 px-1 py-1.5 text-left font-medium',
                  index === step ? 'border-accent text-text' : 'border-line text-muted',
                )}
              >
                <span className={cx('flex size-5 items-center justify-center rounded-full text-xs', index <= step ? 'bg-accent-soft text-accent' : 'bg-sunken')}>
                  {index < step ? <Check size={12} aria-label="Done" /> : index + 1}
                </span>
                <span className="max-sm:sr-only">{label}</span>
              </button>
            </li>
          ))}
        </ol>
        {step === 0 && <ConfigureFields draft={draft} onChange={onChange} />}
        {step === 1 && <TriggerFields draft={draft} onChange={onChange} />}
        {step === 2 && (
          <div className="flex flex-col gap-4">
            <NotifyFields draft={draft} onChange={onChange} />
            <DestinationList
              items={destinations.map(({ type, webhook_url }) => ({ id: webhook_url, type, address: new URL(webhook_url).host }))}
              onRemove={(id) => setDestinations(destinations.filter(({ webhook_url }) => webhook_url !== id))}
            />
            <AddDestination
              onAdd={(one) => setDestinations([...destinations.filter(({ webhook_url }) => webhook_url !== one.webhook_url), one])}
            />
            {draft.people.length === 0 && destinations.length === 0 && <Banner tone="warning">Nobody hears of it like this.</Banner>}
          </div>
        )}
        {step === 3 && <Review draft={draft} destinations={destinations} />}
        {save.error && <Banner tone="danger">{save.error.message}</Banner>}
        <DialogActions>
          <Button onClick={step === 0 ? onClose : () => setStep(step - 1)} disabled={save.isPending}>
            {step === 0 ? 'Cancel' : 'Back'}
          </Button>
          {step < STEPS.length - 1 ? (
            <Button variant="primary" disabled={problem !== null} onClick={() => setStep(step + 1)}>
              Next
            </Button>
          ) : (
            <Button variant="primary" loading={save.isPending} onClick={() => save.mutate()}>
              Create alert
            </Button>
          )}
        </DialogActions>
      </div>
    </Dialog>
  )
}

function Review({ draft, destinations }: { draft: Draft; destinations: NewDestination[] }) {
  const { filter, trigger } = toLogsAlert(draft)
  const rows: [string, string][] = [
    ['Name', draft.name],
    ['Severity', filter.severityLevels?.join(', ') ?? 'All levels'],
    ['Service', filter.serviceNames?.join(', ') ?? 'All services'],
    ...(filter.searchTerm ? ([['Text in the message', filter.searchTerm]] as [string, string][]) : []),
    ...(filter.filterGroup ? ([['Attributes', filter.filterGroup.map(describe).join(', ')]] as [string, string][]) : []),
    ['Fires when', describeTrigger(trigger)],
    ['Checked', trigger.everyMinutes < 15 ? 'Every 2 minutes' : 'Every 15 minutes'],
    ...(draft.cooldown === '0' ? [] : ([['Pause between messages', `${draft.cooldown} minutes`]] as [string, string][])),
    ['Message when it is over', draft.tellEnd ? 'Yes' : 'No'],
    ...(draft.quietFrom && draft.quietTo ? ([['Quiet hours', `${draft.quietFrom} to ${draft.quietTo}`]] as [string, string][]) : []),
    ['E-mail to', draft.people.length === 0 ? 'Nobody' : plural(draft.people.length, 'person', 'people')],
    ['Chats and webhooks', destinations.map(({ type }) => labelOfDestination(type)).join(', ') || 'None'],
  ]
  return (
    <dl aria-label="Review" className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2">
      {rows.map(([name, value]) => (
        <div key={name} className="contents">
          <dt className="text-muted">{name}</dt>
          <dd className="wrap-anywhere">{value}</dd>
        </div>
      ))}
    </dl>
  )
}
