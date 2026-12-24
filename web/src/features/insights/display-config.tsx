import { Pin } from 'lucide-react'
import type { ReactNode } from 'react'

import { Button } from '@/components/button'
import { Select } from '@/components/select'

import { CompareFilter, DateFilter } from './date-filter'
import { hasInterval, whyNot, withDates, withInterval } from './interval'
import { Options } from './options'
import { type EditorProps, NumberBox } from './parts'
import { displayOf, DISPLAYS, type InsightQuery, type QueryInterval, without, withDisplay } from './query'

const INTERVALS: { value: QueryInterval; label: string }[] = [
  { value: 'minute', label: 'minute' },
  { value: 'hour', label: 'hour' },
  { value: 'day', label: 'day' },
  { value: 'week', label: 'week' },
  { value: 'month', label: 'month' },
]
const STICKINESS_DISPLAYS = [
  { value: 'ActionsLineGraph', label: 'Line chart' },
  { value: 'ActionsBar', label: 'Bar chart' },
  { value: 'ActionsAreaGraph', label: 'Area chart' },
  { value: 'ActionsTable', label: 'Table' },
]
const RETENTION_DISPLAYS = [
  { value: 'ActionsTable', label: 'Table' },
  { value: 'ActionsLineGraph', label: 'Line chart' },
]
const FUNNEL_LAYOUTS = [
  { value: 'vertical', label: 'Left to right' },
  { value: 'horizontal', label: 'Top to bottom' },
]

interface DisplayConfigProps extends EditorProps {
  /** Somebody has chosen the interval, so it does not follow the dates. */
  isPinned: boolean
  onPin: (isPinned: boolean) => void
}

/** The bar above the chart: which time on the left, and how it is drawn on the right. */
export function DisplayConfig({ isPinned, onPin, ...props }: DisplayConfigProps) {
  const { query, onChange } = props
  const { kind } = query
  const canCompare = kind === 'TrendsQuery' || kind === 'StickinessQuery' || (kind === 'FunnelsQuery' && query.funnelsFilter?.funnelVizType !== 'time_to_convert')
  return (
    <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line p-2">
      <div className="flex flex-wrap items-center gap-2">
        <DateFilter value={query.dateRange} canExclude={kind !== 'RetentionQuery' && kind !== 'PathsQuery'} onChange={(dates) => onChange(withDates(query, dates, isPinned))} />
        {hasInterval(query) && (
          <span className="flex items-center gap-1.5">
            <span className="text-muted">grouped by</span>
            <IntervalPicker
              query={query}
              onChange={(interval) => {
                onPin(true)
                onChange(withInterval(query, interval))
              }}
            />
            {isPinned && (
              <Button
                size="sm"
                variant="ghost"
                icon={<Pin size={12} fill="currentColor" aria-hidden />}
                aria-label="Unpin interval"
                title="You chose this interval, so it stays when the dates change. Unpin it, and it follows them again."
                onClick={() => {
                  onPin(false)
                  onChange(withDates(query, { date_from: query.dateRange?.date_from ?? '-7d', date_to: query.dateRange?.date_to ?? null }, false))
                }}
              />
            )}
          </span>
        )}
        {kind === 'PathsQuery' && (
          <span className="flex items-center gap-1.5">
            <Select
              inline
              aria-label="Number of steps"
              options={[...new Set([2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 20, query.pathsFilter?.stepLimit ?? 5])].sort((a, b) => a - b).map((steps) => ({ value: String(steps), label: `${steps} steps` }))}
              value={String(query.pathsFilter?.stepLimit ?? 5)}
              onChange={(steps) => onChange({ ...query, pathsFilter: { ...query.pathsFilter, stepLimit: Number(steps) } })}
            />
          </span>
        )}
        {canCompare && <CompareFilter value={query.compareFilter} dates={query.dateRange} onChange={(compareFilter) => onChange(without({ ...query, compareFilter }))} />}
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Options {...props} />
        <KindOfChart query={query} onChange={onChange} />
      </div>
    </div>
  )
}

function IntervalPicker({ query, onChange }: { query: InsightQuery; onChange: (interval: QueryInterval) => void }) {
  // Only trends count by the minute. Others show it if it is stored.
  const shown = INTERVALS.filter(({ value }) => value !== 'minute' || query.kind === 'TrendsQuery' || query.interval === 'minute')
  return (
    <Select
      inline
      aria-label="Interval"
      options={shown.map((option) => {
        const reason = whyNot(query, option.value)
        return { ...option, ...(reason !== undefined && { disabled: true, description: reason }) }
      })}
      value={query.interval ?? 'day'}
      onChange={onChange}
    />
  )
}

/** The select at the right end, which each kind has for itself. */
function KindOfChart({ query, onChange }: Pick<EditorProps, 'query' | 'onChange'>): ReactNode {
  switch (query.kind) {
    case 'TrendsQuery': {
      const display = displayOf(query)
      const known = DISPLAYS.map(({ value, label, hint }) => ({ value: value as string, label: label as string, description: hint as string }))
      // `ActionsStackedBar` and the like are drawn, but not offered twice.
      const options = known.some(({ value }) => value === display) ? known : [...known, { value: display, label: display, description: '' }]
      return <Select inline aria-label="Chart type" options={options} value={display} onChange={(next) => onChange(withDisplay(query, next))} />
    }
    case 'StickinessQuery': {
      const display = query.stickinessFilter?.display ?? 'ActionsLineGraph'
      const value = display.includes('Bar') ? 'ActionsBar' : STICKINESS_DISPLAYS.some((one) => one.value === display) ? display : 'ActionsLineGraph'
      return (
        <Select
          inline
          aria-label="Chart type"
          options={STICKINESS_DISPLAYS}
          value={value}
          onChange={(next) => onChange({ ...query, stickinessFilter: without({ ...query.stickinessFilter, display: next === 'ActionsLineGraph' ? undefined : next }) })}
        />
      )
    }
    case 'RetentionQuery':
      return (
        <Select
          inline
          aria-label="Chart type"
          options={RETENTION_DISPLAYS}
          value={query.retentionFilter?.display === 'ActionsLineGraph' ? 'ActionsLineGraph' : 'ActionsTable'}
          onChange={(next) => onChange({ ...query, retentionFilter: without({ ...query.retentionFilter, display: next === 'ActionsTable' ? undefined : next }) })}
        />
      )
    case 'FunnelsQuery': {
      const filter = query.funnelsFilter ?? {}
      const view = filter.funnelVizType ?? 'steps'
      if (view === 'steps') {
        return (
          <Select
            inline
            aria-label="Direction of the funnel"
            options={FUNNEL_LAYOUTS}
            value={filter.layout ?? 'vertical'}
            onChange={(layout) => onChange({ ...query, funnelsFilter: { ...filter, layout } })}
          />
        )
      }
      if (view !== 'time_to_convert') return null
      return (
        <span className="flex items-center gap-1.5">
          <span className="text-muted">Bins</span>
          <NumberBox
            label="Number of bars"
            optional
            min={1}
            max={90}
            placeholder="Auto"
            value={typeof filter.binCount === 'number' ? filter.binCount : undefined}
            onChange={(binCount) => onChange({ ...query, funnelsFilter: without({ ...filter, binCount }) })}
          />
        </span>
      )
    }
    default:
      return null
  }
}
