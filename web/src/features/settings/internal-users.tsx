import { useQueryClient } from '@tanstack/react-query'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { TextField } from '@/components/field'
import { describeFilter, isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { formatNumber, plural } from '@/lib/format'

import { applyTestAccountFilter, type EnvironmentSettings } from './api'
import { AskDialog } from './ask-dialog'
import { SettingForm, SettingSwitch } from './environment-page'
import { useEnvironmentSave } from './save'

const KEEPS_ONLY = new Set(['exact', 'icontains', 'regex', 'is_set', 'in'])
/** Filters that say whom to keep by name, and so drop everybody else. */
const inclusive = (filters: readonly PropertyFilter[]) =>
  filters.filter((filter) => KEEPS_ONLY.has(filter.operator ?? (filter.type === 'cohort' ? 'in' : 'exact')))

/** So long after the last key a filter is saved. */
const PAUSE = 700

interface PartProps {
  environment: EnvironmentSettings
  disabled: boolean
}

export function InternalUsers({ environment, disabled }: PartProps) {
  const saved = environment.test_account_filters
  const warned = inclusive(saved)
  return (
    <div className="flex max-w-3xl flex-col items-start gap-4">
      <Banner>
        Filters on properties of the person, such as “email does not contain yourcompany.com”, work everywhere, also in
        destinations. A cohort with the condition “not in” works in insights and dashboards too.
      </Banner>
      {warned.length > 0 && (
        <Banner tone="warning">
          <p>
            Some filters keep only the events that fit and hide all others. To leave people out, use a condition such as “does not
            contain”. These are the ones:
          </p>
          <ul className="list-disc pl-5">
            {warned.map((filter, index) => (
              <li key={index}>{describeFilter(filter)}</li>
            ))}
          </ul>
        </Banner>
      )}
      {disabled ? (
        <ul className="list-inside list-disc">
          {saved.map((filter, index) => (
            <li key={index}>{describeFilter(filter)}</li>
          ))}
          {saved.length === 0 && <li className="list-none text-muted">No filters</li>}
        </ul>
      ) : (
        <Filters saved={saved} />
      )}
      <SettingSwitch
        label="Enable this filter on all new insights"
        checked={environment.settings.test_account_filters_default_checked === true}
        toChange={(on) => ({ settings: { test_account_filters_default_checked: on } })}
      />
      <ExistingInsights hasFilters={saved.length > 0} disabled={disabled} />
    </div>
  )
}

/** Saves a moment after the last change, as long as each filter is complete. */
function Filters({ saved }: { saved: PropertyFilter[] }) {
  const { team } = useCurrentProject()
  const { mutate } = useEnvironmentSave().save
  const [edited, setEdited] = useState<PropertyFilter[] | null>(null)
  useEffect(() => {
    if (!edited?.every(isComplete)) return
    const timer = setTimeout(
      () => mutate({ test_account_filters: edited }, { onSuccess: () => setEdited((now) => (now === edited ? null : now)) }),
      PAUSE,
    )
    return () => clearTimeout(timer)
  }, [edited, mutate])
  const shown = edited ?? saved
  return (
    <>
      <PropertyFilterEditor teamId={team.id} filters={shown} onChange={setEdited} />
      <UnsavedGuard when={edited !== null} />
      {!shown.every(isComplete) && <p className="text-xs text-muted">The filters are saved once each of them has a value.</p>}
    </>
  )
}

function ExistingInsights({ hasFilters, disabled }: { hasFilters: boolean; disabled: boolean }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [asked, setAsked] = useState<boolean | null>(null)
  const apply = useMutation({
    mutationFn: (enabled: boolean) => applyTestAccountFilter(team.id, enabled),
    onSuccess: ({ changed }, enabled) => {
      setAsked(null)
      toast.success(`The filter is ${enabled ? 'on' : 'off'} for all insights`, `${plural(changed, 'insight')} changed.`)
      void client.invalidateQueries()
    },
  })
  const word = asked === false ? 'off' : 'on'
  const reason = disabled ? 'Only administrators can do this.' : hasFilters ? undefined : 'Add at least one filter above first'
  return (
    <div>
      <h3 className="font-semibold">Existing insights</h3>
      <p className="mb-2 max-w-160 text-muted">
        Turn the filter on or off for every insight in this project. The default for new insights does not change.
      </p>
      <div className="flex flex-wrap gap-2">
        {[true, false].map((enabled) => (
          <Button
            key={String(enabled)}
            size="sm"
            disabledReason={reason}
            onClick={() => {
              apply.reset()
              setAsked(enabled)
            }}
          >
            {enabled ? 'Turn on for existing insights' : 'Turn off for existing insights'}
          </Button>
        ))}
      </div>
      <AskDialog
        open={asked !== null}
        onClose={() => setAsked(null)}
        title={`Turn the internal and test user filter ${word} for every insight in this project?`}
        confirmLabel={`Turn the filter ${word}`}
        onConfirm={() => asked !== null && apply.mutate(asked)}
        pending={apply.isPending}
        error={apply.error}
      >
        <div className="flex flex-col gap-3">
          <p>
            Every insight, also those that others have made, will {asked === false ? 'stop' : 'start'} to leave out internal and test
            users, whatever it does now. SQL insights have no such filter and stay as they are.
          </p>
          <p>Dashboards follow their insights, unless a dashboard has a filter of its own.</p>
          <Banner tone="warning">
            This cannot be taken back for all at once. To do it the other way round later sets every insight, and does not bring back
            what each one had. The history of an insight says what it was.
          </Banner>
        </div>
      </AskDialog>
    </div>
  )
}

const DAY = 86_400

/** As PostHog has it. */
type EventFilter =
  | { type: 'condition'; field: 'event_name' | 'distinct_id'; operator: 'exact' | 'contains'; value: string }
  | { type: 'and' | 'or'; children: EventFilter[] }
  | { type: 'not'; child: EventFilter }

function describeRule(rule: EventFilter): string {
  if (rule.type === 'condition') {
    const field = rule.field === 'event_name' ? 'the event' : 'the distinct ID'
    return `${field} ${rule.operator === 'exact' ? 'is' : 'contains'} “${rule.value}”`
  }
  if (rule.type === 'not') return `not (${describeRule(rule.child)})`
  const parts = rule.children.map((child) => (child.type === 'condition' ? describeRule(child) : `(${describeRule(child)})`))
  return parts.join(` ${rule.type} `)
}

/** Old events, and the rules that came along from PostHog. */
export function DroppedEvents({ environment, disabled }: PartProps) {
  const { save } = useEnvironmentSave({ message: 'Rule removed' })
  const oldest = environment.drop_events_older_than_seconds
  const filter = environment.settings.event_filter as EventFilter | null | undefined
  // Each of these drops events by itself, so each can be taken away.
  const rules = !filter ? [] : filter.type === 'or' ? filter.children : [filter]
  return (
    <div className="flex flex-col gap-4">
      <SettingForm
        saved={{ events: oldest === null || oldest === undefined ? '' : String(oldest / DAY) }}
        toChange={({ events = '' }) => ({ drop_events_older_than_seconds: events === '' ? null : Math.round(Number(events) * DAY) })}
      >
        {({ events }, edit, isOff) => (
          <TextField
            label="Refuse events older than, in days"
            name="drop_events_older_than_seconds"
            hint={`By the time of the event when it arrives. Empty means that all are taken. At most ${formatNumber(36_500)}.`}
            type="number"
            min={1}
            max={36_500}
            step="any"
            value={events}
            onValueChange={(events) => edit({ events })}
            disabled={isOff}
          />
        )}
      </SettingForm>
      {rules.length > 0 && (
        <ul aria-label="Rules" className="flex max-w-3xl flex-col gap-2">
          {rules.map((one, index) => (
            <li key={index} className="flex items-center justify-between gap-3">
              <span className="wrap-anywhere">{describeRule(one)}</span>
              {!disabled && (
                <Button
                  size="sm"
                  aria-label={`Store events again where ${describeRule(one)}`}
                  loading={save.isPending}
                  onClick={() => {
                    const children = rules.toSpliced(index, 1)
                    save.mutate({ settings: { event_filter: children.length > 0 ? { type: 'or', children } : null } })
                  }}
                >
                  Store them again
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
