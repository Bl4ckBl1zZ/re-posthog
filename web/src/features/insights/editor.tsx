import { ChevronDown, ChevronRight, Plus, X } from 'lucide-react'
import { useState } from 'react'

import type { TrendResult } from '@/charts'
import { Button, IconButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Input } from '@/components/field'
import { type FilterGroups, toGroups } from '@/components/property-filter/groups'
import { FilterGroupsEditor } from '@/components/property-filter/groups-editor'
import { Select } from '@/components/select'
import { BreakdownPicker } from '@/components/series/breakdown-picker'
import { seriesLetter } from '@/components/series/series'
import { SeriesEditor } from '@/components/series/series-editor'
import { Checkbox, Switch } from '@/components/switch'

import { FunnelSettings } from './funnel-settings'
import { Drawing, type EditorProps, Goals, Notes, NumberBox, Section, Setting } from './parts'
import { isStacked as isStack } from './looks'
import { PathSettings } from './path-settings'
import {
  CONFIDENCE,
  displayOf,
  drawnLike,
  type FormulaNode,
  formulasOf,
  type InsightQuery,
  isTotal,
  movingAverageOf,
  type QueryInterval,
  type TrendsFilter,
  without,
  withFormulas,
} from './query'
import { ResultLooks } from './result-looks'
import { RetentionSettings } from './retention-settings'

const NO_BREAKDOWN = {}

/** Everything about what is counted. The controls above the chart are in `QueryToolbar`. */
export function QueryEditor(props: EditorProps) {
  const { teamId, query, onChange } = props
  const { kind } = query
  const series = query.series ?? []
  const change = (next: Partial<InsightQuery>) => onChange(without({ ...query, ...next }))
  const canBreakDown = kind === 'TrendsQuery' || kind === 'FunnelsQuery' || kind === 'RetentionQuery'
  return (
    <div className="flex min-w-0 flex-col">
      {kind === 'TrendsQuery' && (
        <Section title="Series">
          <SeriesEditor teamId={teamId} series={series} onChange={(next) => change({ series: next })} canCombine />
          <Formulas {...props} />
        </Section>
      )}
      {kind === 'StickinessQuery' && (
        <Section title="Series">
          <SeriesEditor teamId={teamId} series={series} onChange={(next) => change({ series: next })} math="stickiness" canCombine />
        </Section>
      )}
      {kind === 'LifecycleQuery' && (
        <Section title="Event">
          <SeriesEditor teamId={teamId} series={series} onChange={(next) => change({ series: next })} math="none" max={1} />
        </Section>
      )}
      {kind === 'FunnelsQuery' && <FunnelSettings {...props} />}
      {kind === 'RetentionQuery' && <RetentionSettings {...props} />}
      {kind === 'PathsQuery' && <PathSettings {...props} />}
      <Section title="Filters">
        <FilterGroupsEditor
          teamId={teamId}
          groups={toGroups(query.properties)}
          onChange={(groups: FilterGroups) => change({ properties: groups.values.length > 0 ? groups : undefined })}
        />
        <Switch
          label="Leave out internal and test users"
          checked={query.filterTestAccounts ?? false}
          onChange={(filterTestAccounts) => change({ filterTestAccounts })}
        />
      </Section>
      {canBreakDown && (
        <Section title="Breakdown">
          <BreakdownPicker
            teamId={teamId}
            value={query.breakdownFilter ?? NO_BREAKDOWN}
            onChange={(filter) => change({ breakdownFilter: Object.keys(filter).length > 0 ? filter : undefined })}
            max={kind === 'TrendsQuery' ? 3 : 1}
          />
        </Section>
      )}
      {kind === 'TrendsQuery' && <TrendsLook {...props} />}
      {kind === 'StickinessQuery' && <StickinessSettings {...props} />}
      {kind === 'LifecycleQuery' && <LifecycleSettings {...props} />}
    </div>
  )
}

function Formulas({ query, onChange }: EditorProps) {
  const filter = query.trendsFilter ?? {}
  const formulas = formulasOf(filter)
  const change = (next: FormulaNode[]) => onChange({ ...query, trendsFilter: withFormulas(filter, next) })
  const letters = (query.series ?? []).map((_, index) => seriesLetter(index))
  return (
    <>
      {formulas.map((node, index) => (
        <div key={index} className="flex items-center gap-2">
          <Input
            mono
            aria-label={`Formula ${index + 1}`}
            placeholder={letters.length > 1 ? `${letters[0]} / ${letters[1]} * 100` : 'A * 100'}
            value={node.formula}
            onValueChange={(formula) => change(formulas.with(index, { ...node, formula }))}
          />
          <Input
            aria-label={`Name of formula ${index + 1}`}
            placeholder="Name"
            value={node.custom_name ?? ''}
            onValueChange={(name) => change(formulas.with(index, without({ ...node, custom_name: name || undefined })))}
          />
          <IconButton
            label={`Remove formula ${index + 1}`}
            icon={<X size={14} aria-hidden />}
            onClick={() => change(formulas.toSpliced(index, 1))}
          />
        </div>
      ))}
      <div>
        <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => change([...formulas, { formula: '' }])}>
          Add formula
        </Button>
      </div>
    </>
  )
}

const FORMATS = [
  { value: 'numeric', label: 'Number' },
  { value: 'short', label: 'Short number' },
  { value: 'percentage', label: 'Percent (0 to 100)' },
  { value: 'percentage_scaled', label: 'Percent (0 to 1)' },
  { value: 'duration', label: 'Duration (s)' },
  { value: 'duration_ms', label: 'Duration (ms)' },
  { value: 'currency', label: 'Currency' },
]

const SMOOTHING = [
  { value: '1', label: 'None' },
  { value: '7', label: '7 days' },
  { value: '28', label: '28 days' },
]

const SUMMARIES = [
  { value: 'total', label: 'Total' },
  { value: 'average', label: 'Average' },
  { value: 'latest', label: 'Latest value' },
]

/** Displays without a series for each result. */
const WITHOUT_LOOKS = ['BoldNumber', 'Metric', 'BoxPlot', 'CalendarHeatmap', 'TwoDimensionalHeatmap', 'WorldMap']

/**
 * Behind a button, unless one of them is set: they are many, and most people need none. Each switch
 * also takes a while to draw.
 */
const RARE = [
  'minDecimalPlaces',
  'showMultipleYAxes',
  'showTrendLines',
  'showMovingAverage',
  'showConfidenceIntervals',
  'yAxisStartAtZero',
  'yAxisMin',
  'yAxisMax',
  'xAxisLabel',
  'yAxisLabel',
  'showAlertThresholdLines',
  'showAnnotations',
  'annotationsScope',
] as const satisfies (keyof TrendsFilter)[]

/** Charts of totals with a legend. */
const HAS_LEGEND = ['ActionsBarValue', 'ActionsProportionBar', 'ActionsPie', 'ActionsDonut']

/** On without a setting. */
const USUAL: readonly string[] = ['yAxisStartAtZero', 'showAnnotations']

function TrendsLook({ query, onChange, results }: EditorProps) {
  const filter = query.trendsFilter ?? {}
  const change = (next: Partial<TrendsFilter>) => onChange({ ...query, trendsFilter: without({ ...filter, ...next }) })
  const display = displayOf(query)
  const overTime = !isTotal(display)
  const isStacked = isStack(display)
  const isLines = overTime && !isStacked && !display.includes('Bar') && !WITHOUT_LOOKS.includes(display)
  const hasAxes = overTime && !WITHOUT_LOOKS.includes(display)
  const isLog = filter.yAxisScaleType === 'log10'
  const fromZero = filter.yAxisStartAtZero !== false
  const isShares = isStacked && filter.showPercentStackView === true
  const hasRange = hasAxes && !display.includes('Bar') && !isLog && !isShares
  const { smooth, legendPosition = 'top' } = drawnLike(filter)
  const rare = RARE.filter((key) => filter[key] !== undefined && filter[key] !== USUAL.includes(key)).length + Number(smooth) + Number(legendPosition !== 'top')
  const [isOpen, setIsOpen] = useState(rare > 0)
  return (
    <Section title="Look">
      <Setting label="Values">
        <Select inline aria-label="Format of values" options={FORMATS} value={filter.aggregationAxisFormat ?? 'numeric'} onChange={(aggregationAxisFormat) => change({ aggregationAxisFormat })} />
      </Setting>
      <Setting label="Around values">
        <div className="w-20">
          <Input aria-label="Text before values" placeholder="Before" value={filter.aggregationAxisPrefix ?? ''} onValueChange={(text) => change({ aggregationAxisPrefix: text || undefined })} />
        </div>
        <div className="w-20">
          <Input aria-label="Text after values" placeholder="After" value={filter.aggregationAxisPostfix ?? ''} onValueChange={(text) => change({ aggregationAxisPostfix: text || undefined })} />
        </div>
      </Setting>
      <Setting label="Decimals">
        <NumberBox label="Decimals" optional min={0} max={10} placeholder="Auto" value={filter.decimalPlaces} onChange={(decimalPlaces) => change({ decimalPlaces })} />
      </Setting>
      {overTime && (query.interval ?? 'day') === 'day' && (
        <Setting label="Smoothing">
          <Select inline aria-label="Smoothing" options={SMOOTHING} value={String(filter.smoothingIntervals ?? 1)} onChange={(value) => change({ smoothingIntervals: value === '1' ? undefined : Number(value) })} />
        </Setting>
      )}
      {isStacked && (
        <Switch label="Show shares of 100%" checked={filter.showPercentStackView ?? false} onChange={(showPercentStackView) => change({ showPercentStackView })} />
      )}
      {overTime && !isStacked && (
        <Switch label="Logarithmic scale" checked={isLog} onChange={(log) => change({ yAxisScaleType: log ? 'log10' : undefined })} />
      )}
      {hasAxes && (
        <Switch label="Show values on the chart" checked={filter.showValuesOnSeries ?? false} onChange={(on) => change({ showValuesOnSeries: on || undefined })} />
      )}
      {display === 'Metric' && (
        <>
          <Setting label="Number">
            <Select inline aria-label="What the number is" options={SUMMARIES} value={filter.metricSummary ?? 'total'} onChange={(value) => change({ metricSummary: value === 'total' ? undefined : value })} />
          </Setting>
          <Switch label="Show the change" checked={filter.metricShowChange !== false} onChange={(on) => change({ metricShowChange: on ? undefined : false })} />
        </>
      )}
      {overTime && <Goals goals={filter.goalLines ?? []} onChange={(goals) => change({ goalLines: goals.length > 0 ? goals : undefined })} />}
      <div>
        <Button size="sm" variant="ghost" aria-expanded={isOpen} icon={isOpen ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />} onClick={() => setIsOpen(!isOpen)}>
          {!isOpen && rare > 0 ? `More looks (${rare} set)` : 'More looks'}
        </Button>
      </div>
      {isOpen && (
        <>
          {hasAxes && <Notes filter={filter} onChange={change} />}
          {(hasAxes || HAS_LEGEND.includes(display)) && <Drawing filter={filter} hasLines={hasAxes && !display.includes('Bar')} onChange={change} />}
          {hasAxes && (
            <Switch label="Show the limits of its alerts" checked={filter.showAlertThresholdLines ?? false} onChange={(on) => change({ showAlertThresholdLines: on || undefined })} />
          )}
          {hasAxes && !isStacked && (
            <Switch label="Own axes for results of other sizes" checked={filter.showMultipleYAxes ?? false} onChange={(on) => change({ showMultipleYAxes: on || undefined })} />
          )}
          {isLines && !isLog && (
            <>
              <Switch label="Show trend lines" checked={filter.showTrendLines ?? false} onChange={(on) => change({ showTrendLines: on || undefined })} />
              <Switch label="Show a moving average" checked={filter.showMovingAverage ?? false} onChange={(on) => change({ showMovingAverage: on || undefined })} />
              {filter.showMovingAverage && (
                <Setting label="Average of">
                  <NumberBox label="Periods of the moving average" min={2} max={100} value={movingAverageOf(query)} onChange={(movingAverageIntervals) => change({ movingAverageIntervals })} />
                  <span className="text-muted">periods</span>
                </Setting>
              )}
              <Switch label="Show confidence bands" checked={filter.showConfidenceIntervals ?? false} onChange={(on) => change({ showConfidenceIntervals: on || undefined })} />
              {filter.showConfidenceIntervals && (
                <Setting label="Confidence">
                  <NumberBox label="Confidence in percent" whole={false} min={1} max={99.9} value={filter.confidenceLevel ?? CONFIDENCE} onChange={(confidenceLevel) => change({ confidenceLevel })} />
                  <span className="text-muted">%</span>
                </Setting>
              )}
            </>
          )}
          {hasRange && (
            <>
              <Switch label="Start the axis at zero" checked={fromZero} onChange={(on) => change({ yAxisStartAtZero: on ? undefined : false })} />
              {!fromZero && (
                <Setting label="Axis from">
                  <NumberBox label="Lowest value of the axis" optional whole={false} placeholder="Auto" value={filter.yAxisMin} onChange={(yAxisMin) => change({ yAxisMin })} />
                </Setting>
              )}
              <Setting label="Axis to">
                <NumberBox label="Highest value of the axis" optional whole={false} placeholder="Auto" value={filter.yAxisMax} onChange={(yAxisMax) => change({ yAxisMax })} />
              </Setting>
            </>
          )}
          {hasAxes && (
            <Setting label="Axis names">
              <div className="w-20">
                <Input aria-label="Name of the horizontal axis" placeholder="Below" value={filter.xAxisLabel ?? ''} onValueChange={(text) => change({ xAxisLabel: text || undefined })} />
              </div>
              <div className="w-20">
                <Input aria-label="Name of the vertical axis" placeholder="Beside" value={filter.yAxisLabel ?? ''} onValueChange={(text) => change({ yAxisLabel: text || undefined })} />
              </div>
            </Setting>
          )}
          <Setting label="Fewest decimals">
            <NumberBox label="Fewest decimals" optional min={0} max={10} placeholder="Auto" value={filter.minDecimalPlaces} onChange={(minDecimalPlaces) => change({ minDecimalPlaces })} />
          </Setting>
        </>
      )}
      {Array.isArray(results) && !WITHOUT_LOOKS.includes(display) && <ResultLooks query={query} onChange={onChange} results={results as TrendResult[]} />}
    </Section>
  )
}

const CRITERIA = [
  { value: 'gte', label: 'at least' },
  { value: 'exact', label: 'exactly' },
  { value: 'lte', label: 'at most' },
]

function StickinessSettings({ query, onChange }: EditorProps) {
  const filter = query.stickinessFilter ?? {}
  const change = (next: Partial<typeof filter>) => onChange({ ...query, stickinessFilter: without({ ...filter, ...next }) })
  const criteria = filter.stickinessCriteria ?? { operator: 'gte', value: 1 }
  return (
    <Section title="Counting">
      <Setting label="Active means">
        <Select inline aria-label="How often in a period" options={CRITERIA} value={criteria.operator} onChange={(operator) => change({ stickinessCriteria: { ...criteria, operator } })} />
        <NumberBox label="Number of events" min={1} value={criteria.value} onChange={(value = 1) => change({ stickinessCriteria: { ...criteria, value } })} />
        <span className="text-muted">events in the {query.interval ?? 'day'}</span>
      </Setting>
      <Switch
        label="Count people who were active on that many or more"
        checked={filter.computedAs === 'cumulative'}
        onChange={(on) => change({ computedAs: on ? 'cumulative' : undefined })}
      />
      <Switch label="Draw bars" checked={filter.display?.includes('Bar') ?? false} onChange={(on) => change({ display: on ? 'ActionsBar' : undefined })} />
    </Section>
  )
}

const STATES = ['new', 'returning', 'resurrecting', 'dormant']

function LifecycleSettings({ query, onChange }: EditorProps) {
  const shown = query.lifecycleFilter?.toggledLifecycles ?? STATES
  const toggle = (state: string, on: boolean) => {
    const next = STATES.filter((item) => (item === state ? on : shown.includes(item)))
    const toggledLifecycles = next.length === STATES.length ? undefined : next
    onChange({ ...query, lifecycleFilter: without({ ...query.lifecycleFilter, toggledLifecycles }) })
  }
  return (
    <Section title="Shown">
      {STATES.map((state) => (
        <Checkbox key={state} label={`${state[0]?.toUpperCase()}${state.slice(1)}`} checked={shown.includes(state)} onChange={(on) => toggle(state, on)} />
      ))}
    </Section>
  )
}

const INTERVALS: { value: QueryInterval; label: string }[] = [
  { value: 'minute', label: 'per minute' },
  { value: 'hour', label: 'per hour' },
  { value: 'day', label: 'per day' },
  { value: 'week', label: 'per week' },
  { value: 'month', label: 'per month' },
]

const COMPARISONS = [
  { value: 'none', label: 'No comparison' },
  { value: 'previous', label: 'Compare to the period before' },
  { value: '-1w', label: 'Compare to 1 week earlier' },
  { value: '-1m', label: 'Compare to 1 month earlier' },
  { value: '-1y', label: 'Compare to 1 year earlier' },
]

/** Dates, interval and comparison, above the chart. */
export function QueryToolbar({ query, onChange }: Omit<EditorProps, 'teamId'>) {
  const { kind, dateRange, compareFilter } = query
  const hasInterval =
    kind === 'StickinessQuery' ||
    kind === 'LifecycleQuery' ||
    (kind === 'TrendsQuery' && !isTotal(displayOf(query))) ||
    (kind === 'FunnelsQuery' && query.funnelsFilter?.funnelVizType === 'trends')
  const canCompare = kind === 'TrendsQuery' || kind === 'StickinessQuery' || kind === 'FunnelsQuery'
  const comparison = compareFilter?.compare ? compareFilter.compare_to || 'previous' : 'none'
  const comparisons = COMPARISONS.some(({ value }) => value === comparison)
    ? COMPARISONS
    : [...COMPARISONS, { value: comparison, label: `Compare to ${comparison.replace(/^-/, '')} earlier` }]
  return (
    <>
      <DateRangePicker
        value={{ date_from: dateRange?.date_from ?? '-7d', date_to: dateRange?.date_to ?? null }}
        onChange={(range) => onChange({ ...query, dateRange: { ...dateRange, ...range } })}
      />
      {hasInterval && (
        <Select
          inline
          aria-label="Interval"
          options={kind === 'TrendsQuery' || query.interval === 'minute' ? INTERVALS : INTERVALS.slice(1)}
          value={query.interval ?? 'day'}
          onChange={(interval) => onChange({ ...query, interval })}
        />
      )}
      {canCompare && (
        <Select
          inline
          aria-label="Comparison"
          options={comparisons}
          value={comparison}
          onChange={(value) =>
            onChange(
              without({
                ...query,
                compareFilter:
                  value === 'none' ? undefined : value === 'previous' ? { compare: true } : { compare: true, compare_to: value },
              }),
            )
          }
        />
      )}
    </>
  )
}
