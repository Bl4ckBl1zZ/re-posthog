import { type ReactNode, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field } from '@/components/field'
import { Form } from '@/components/form'
import { type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { Select } from '@/components/select'
import { breakdownsOf, cohortsOf } from '@/components/series/breakdown'
import { BreakdownPicker } from '@/components/series/breakdown-picker'
import { Switch } from '@/components/switch'

import type { DashboardFilters, Tile } from './api'
import { DatesPicker } from './dates-picker'
import { completeFilters, INTERVALS, TestUsersPicker } from './filter-bar'
import { conditionsOf } from './insight-info'
import { innerQuery, insightName } from './names'

const INHERIT = 'inherit'
/** The kinds that the server groups by time, and that it can break down. */
const WITH_INTERVAL = ['TrendsQuery', 'FunnelsQuery', 'StickinessQuery', 'LifecycleQuery']
const WITH_BREAKDOWN = ['TrendsQuery', 'FunnelsQuery', 'RetentionQuery']

interface OverrideDialogProps {
  tile: Tile
  onClose: () => void
  pending: boolean
  error: Error | null
  onSave: (filters: DashboardFilters) => void
}

/** Filters that only one tile has. */
export function OverrideDialog({ tile, onClose, pending, error, onSave }: OverrideDialogProps) {
  const teamId = useTeamId()
  const [filters, setFilters] = useState<DashboardFilters>(tile.filters_overrides ?? {})
  // Groups are shown as one list, as long as nobody changes them.
  const [properties, setProperties] = useState<PropertyFilter[]>(() => conditionsOf(tile.filters_overrides?.properties))
  const [isChanged, setChanged] = useState(false)
  const change = (next: Partial<DashboardFilters>) => setFilters((before) => ({ ...before, ...next }))
  const kind = tile.insight ? innerQuery(tile.insight.query).kind : ''
  const ignores = filters.ignoreDashboardFilters === true
  const inherit = ignores ? 'As the insight has it' : 'Inherit from the dashboard'
  const hasOwn = Object.keys(completeFilters(filters)).length > 0 || properties.length > 0
  const { interval } = filters
  const intervals = [{ value: INHERIT, label: inherit }, ...INTERVALS.map((value): { value: string; label: string } => ({ value, label: value.charAt(0).toUpperCase() + value.slice(1) }))]
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => !open && onClose()}
      title={tile.insight ? `Set override for ${insightName(tile.insight)}` : 'Set override'}
      description="Filters for this tile only. Conditions come on top of those of the dashboard. Dates, interval, breakdown and test users replace them."
    >
      <Form error={error} onSubmit={() => onSave(completeFilters(isChanged ? { ...filters, properties } : filters))}>
        <Switch
          label="Ignore the dashboard’s filters"
          hint="The tile shows its insight as it is saved, with only what is set here."
          checked={ignores}
          onChange={(on) => setFilters(({ ignoreDashboardFilters: _, ...rest }) => (on ? { ...rest, ignoreDashboardFilters: true } : rest))}
        />
        <Part title="Time">
          <DatesPicker label="Dates" placeholder={inherit} value={filters} onChange={change} />
          <div className="w-60">
            <Field label="Interval" hint={WITH_INTERVAL.includes(kind) ? undefined : 'This kind of insight has none.'}>
              <Select
                disabled={!WITH_INTERVAL.includes(kind)}
                value={interval ?? INHERIT}
                options={interval && !intervals.some(({ value }) => value === interval) ? [...intervals, { value: interval, label: interval }] : intervals}
                onChange={(next) => change({ interval: next === INHERIT ? null : next })}
              />
            </Field>
          </div>
        </Part>
        <Part title="Filters">
          <div className="w-full">
            <PropertyFilterEditor
              teamId={teamId}
              filters={properties}
              onChange={(next) => {
                setProperties(next)
                setChanged(true)
              }}
            />
          </div>
          <div className="w-72">
            <TestUsersPicker inherit={inherit} value={filters.filterTestAccounts} onChange={(filterTestAccounts) => change({ filterTestAccounts })} />
          </div>
        </Part>
        <Part title="Display">
          {WITH_BREAKDOWN.includes(kind) ? (
            <div className="w-full">
              <BreakdownPicker
                teamId={teamId}
                value={filters.breakdown_filter ?? {}}
                max={1}
                onChange={(next) => change({ breakdown_filter: breakdownsOf(next).length > 0 || cohortsOf(next).length > 0 ? next : null })}
              />
            </div>
          ) : (
            <p className="text-muted">This kind of insight cannot be broken down.</p>
          )}
        </Part>
        <DialogActions>
          <span className="mr-auto">
            {hasOwn && (
              <Button
                variant="ghost"
                onClick={() => {
                  setFilters({})
                  setProperties([])
                  setChanged(true)
                }}
              >
                Clear all
              </Button>
            )}
          </span>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={pending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-2 border-t border-line pt-3">
      <h3 className="font-medium">{title}</h3>
      <div className="flex flex-wrap items-end gap-3">{children}</div>
    </section>
  )
}
