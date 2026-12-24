import { Filter, TriangleAlert } from 'lucide-react'

import { Button } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Popover } from '@/components/popover'
import { isComplete, PropertyFilterEditor } from '@/components/property-filter'
import { Switch } from '@/components/switch'

import { type Draft, filtersWithoutTime, usesFilters } from './node'
import { Dot } from './variables'

interface FiltersMenuProps {
  teamId: number
  sql: string
  filters: Draft['filters']
  onChange: (filters: Draft['filters']) => void
  onInsert: (text: string) => void
}

const hasFilters = ({ dateRange, properties, filterTestAccounts }: Draft['filters']) =>
  !!dateRange?.date_from || !!dateRange?.date_to || (properties?.some(isComplete) ?? false) || filterTestAccounts === true

/** What stands for `{filters}` in the text. */
export function FiltersMenu({ teamId, sql, filters, onChange, onInsert }: FiltersMenuProps) {
  const isSet = hasFilters(filters)
  const isUsed = usesFilters(sql)
  const hasTime = !!filters.dateRange?.date_from && filters.dateRange.date_from !== 'all'
  const warning =
    isSet && !isUsed
      ? 'These filters do nothing yet: the query has no {filters} placeholder.'
      : hasTime && isUsed && filtersWithoutTime(sql)
        ? 'The time range does nothing: {filters(...)} does not say which column is the timestamp.'
        : null
  return (
    <Popover
      label="Filters"
      trigger={
        <Button size="sm" variant="ghost" icon={warning ? <TriangleAlert size={14} className="text-warning" aria-hidden /> : <Filter size={14} aria-hidden />}>
          Filters
          {isSet && <Dot label={warning ?? 'Filters are set'} />}
        </Button>
      }
    >
      <div className="flex w-[360px] max-w-full flex-col gap-3 p-3">
        <p className="text-xs text-muted">
          Filters apply wherever the query has the <code>{'{filters}'}</code> placeholder, usually in <code>WHERE</code>. Then the time range and filters of a dashboard work too.
        </p>
        {warning && (
          <p role="status" className="rounded-md bg-warning-soft px-2 py-1.5 text-xs text-warning">
            {warning}
          </p>
        )}
        <section aria-label="Time range" className="flex flex-col items-start gap-1">
          <h3 className="font-medium">Time range</h3>
          <DateRangePicker value={filters.dateRange ?? { date_from: 'all', date_to: null }} onChange={(dateRange) => onChange({ ...filters, dateRange })} />
        </section>
        <section aria-label="Property filters" className="flex flex-col items-start gap-1">
          <h3 className="font-medium">Property filters</h3>
          <PropertyFilterEditor teamId={teamId} filters={filters.properties ?? []} onChange={(properties) => onChange({ ...filters, properties })} />
        </section>
        <Switch label="Filter out internal and test users" checked={filters.filterTestAccounts ?? false} onChange={(filterTestAccounts) => onChange({ ...filters, filterTestAccounts })} />
        <div className="flex flex-wrap gap-2 border-t border-line pt-3">
          <Button size="sm" onClick={() => onInsert('{filters}')}>
            Insert placeholder
          </Button>
          <Button size="sm" variant="ghost" disabled={!isSet && !filters.properties?.length} onClick={() => onChange({})}>
            Reset filters
          </Button>
        </div>
      </div>
    </Popover>
  )
}
