import { type ReactNode, useState } from 'react'

import type { FunnelStepsResult, TrendResult } from '@/charts'
import { Button } from '@/components/button'
import { Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { Tabs } from '@/components/tabs'

import { SMOOTHING } from './interval'
import { isStacked as isStack } from './looks'
import { Drawing, type EditorProps, LineStyle, Notes, NumberBox, Setting } from './parts'
import {
  CONFIDENCE,
  displayOf,
  drawnLike,
  type FunnelsFilter,
  type InsightQuery,
  isTotal,
  type LifecycleFilter,
  movingAverageOf,
  type RetentionFilter,
  type StickinessFilter,
  type TrendsFilter,
  without,
} from './query'
import { FunnelLooks, ResultLooks } from './result-looks'
import { periodNames } from './retention-settings'

const FORMATS = [
  { value: 'numeric', label: 'None' },
  { value: 'short', label: 'Short (1.2K)' },
  { value: 'duration', label: 'Duration (s)' },
  { value: 'duration_ms', label: 'Duration (ms)' },
  { value: 'percentage', label: 'Percent (0-100)' },
  { value: 'percentage_scaled', label: 'Percent (0-1)' },
  { value: 'currency', label: 'Currency' },
]
const SUMMARIES = [
  { value: 'total', label: 'Total' },
  { value: 'average', label: 'Average' },
  { value: 'latest', label: 'Latest value' },
]
const SCALES = [
  { value: 'linear', label: 'Linear' },
  { value: 'log10', label: 'Logarithmic' },
]
const NOTE_STYLES = [
  { value: 'markers', label: 'Markers', description: 'A mark below the day.' },
  { value: 'lines', label: 'Lines', description: 'Also a line through the chart.' },
  { value: 'hover', label: 'On hover', description: 'Marks only while the mouse is on the chart.' },
]
/** PostHog's names. Without one it is the table. */
const ON_DASHBOARDS = [
  { value: 'table_only', label: 'Table' },
  { value: 'graph_only', label: 'Graph' },
  { value: 'all', label: 'Graph and table' },
]

/** Charts without a colour and a name for each result. */
const WITHOUT_LOOKS = ['BoldNumber', 'Metric', 'BoxPlot', 'CalendarHeatmap', 'TwoDimensionalHeatmap', 'WorldMap']
const HAS_LEGEND = ['ActionsBarValue', 'ActionsProportionBar', 'ActionsPie', 'ActionsDonut']

/** What a look is when nobody has chosen it, for those that are not simply off. */
const USUAL: Record<string, unknown> = {
  yAxisStartAtZero: true,
  showAnnotations: true,
  annotationsStyle: 'markers',
  yAxisScaleType: 'linear',
  aggregationAxisFormat: 'numeric',
  smoothingIntervals: 1,
  metricSummary: 'total',
  metricShowChange: true,
  stacked: true,
  dashboardDisplay: 'table_only',
  cohortLabelStartIndex: 0,
  excludeBoxPlotOutliers: true,
  resultCustomizationBy: 'value',
}

const LOOKS: Record<string, readonly string[]> = {
  trendsFilter: [
    'aggregationAxisFormat',
    'aggregationAxisPrefix',
    'aggregationAxisPostfix',
    'decimalPlaces',
    'minDecimalPlaces',
    'showPercentStackView',
    'stackBreakdownValues',
    'yAxisScaleType',
    'showLegend',
    'showValuesOnSeries',
    'showLabelsOnSeries',
    'xAxisLabel',
    'yAxisLabel',
    'yAxisStartAtZero',
    'yAxisMin',
    'yAxisMax',
    'showMultipleYAxes',
    'showTrendLines',
    'showMovingAverage',
    'showConfidenceIntervals',
    'showAlertThresholdLines',
    'showAnnotations',
    'annotationsScope',
    'annotationsStyle',
    'smoothingIntervals',
    'metricSummary',
    'metricShowChange',
    'resultCustomizationBy',
    'excludeBoxPlotOutliers',
  ],
  funnelsFilter: ['showSummaryOnDashboards', 'showValuesOnSeries', 'showTrendLines', 'showAnnotations', 'annotationsScope', 'showLegend', 'hideIncompleteConversionWindowPeriods'],
  retentionFilter: ['dashboardDisplay', 'cohortLabelStartIndex', 'showMeanLine', 'showTrendLines'],
  stickinessFilter: ['showLegend', 'showValuesOnSeries', 'showMultipleYAxes'],
  lifecycleFilter: ['showLegend', 'showValuesOnSeries', 'showPercentagesOnSeries', 'stacked'],
}

/** How many looks are not as usual, for the button. */
export function changedLooks(query: InsightQuery): number {
  let count = 0
  for (const [name, keys] of Object.entries(LOOKS)) {
    const filter = query[name]
    if (typeof filter !== 'object' || filter === null) continue
    const values = filter as Record<string, unknown>
    count += keys.filter((key) => {
      const value = values[key]
      if (value === undefined || value === null || value === '') return false
      return value !== (Object.hasOwn(USUAL, key) ? USUAL[key] : false)
    }).length
    if ((values.chartStyle as { curve?: unknown } | null | undefined)?.curve === 'linear') count++
  }
  return count
}

interface Tab {
  value: 'general' | 'axes' | 'lines'
  label: string
  content: ReactNode
}

const Items = ({ children }: { children: ReactNode }) => <div className="flex flex-col gap-3">{children}</div>
const Heading = ({ children }: { children: string }) => <h3 className="pt-1 text-xs font-medium text-muted">{children}</h3>

/** Every look of the chart, behind one button. */
export function Options(props: EditorProps) {
  const [tab, setTab] = useState<Tab['value']>('general')
  const tabs = tabsOf(props)
  if (tabs.length === 0) return null
  const count = changedLooks(props.query)
  const shown = tabs.some(({ value }) => value === tab) ? tab : 'general'
  return (
    <Popover label="Options" align="end" trigger={<Button size="sm">Options{count > 0 && <span className="text-muted">({count})</span>}</Button>}>
      <div className="w-80 max-w-full p-3">
        {tabs.length === 1 ? tabs[0]!.content : <Tabs label="Options" tabs={tabs} value={shown} onChange={setTab} />}
      </div>
    </Popover>
  )
}

function tabsOf(props: EditorProps): Tab[] {
  switch (props.query.kind) {
    case 'TrendsQuery':
      return trendsTabs(props)
    case 'FunnelsQuery':
      return [{ value: 'general', label: 'General', content: <FunnelOptions {...props} /> }]
    case 'RetentionQuery':
      return [{ value: 'general', label: 'General', content: <RetentionLooks {...props} /> }]
    case 'StickinessQuery':
      return [{ value: 'general', label: 'General', content: <StickinessLooks {...props} /> }]
    case 'LifecycleQuery':
      return [{ value: 'general', label: 'General', content: <LifecycleLooks {...props} /> }]
    default:
      return []
  }
}

/** The part of the insight around the query that has the total of a pie. */
export const PIE_OPTIONS = 'ActionsPie'

function trendsTabs({ query, onChange, results, vizOptions, onVizOptions }: EditorProps): Tab[] {
  const filter = query.trendsFilter ?? {}
  const change = (next: Partial<TrendsFilter>) => onChange({ ...query, trendsFilter: without({ ...filter, ...next }) })
  const display = displayOf(query)
  const overTime = !isTotal(display)
  const isStacked = isStack(display)
  const hasAxes = overTime && !WITHOUT_LOOKS.includes(display)
  const isLines = hasAxes && !isStacked && !display.includes('Bar')
  const isLog = filter.yAxisScaleType === 'log10'
  const fromZero = filter.yAxisStartAtZero !== false
  const isShares = isStacked && filter.showPercentStackView === true
  const hasRange = hasAxes && !display.includes('Bar') && !isLog && !isShares
  const isPie = display === 'ActionsPie' || display === 'ActionsDonut'
  const smoothing = SMOOTHING[query.interval ?? 'day']
  const broken = Object.keys(query.breakdownFilter ?? {}).length > 0
  const { smooth } = drawnLike(filter)
  const tabs: Tab[] = [
    {
      value: 'general',
      label: 'General',
      content: (
        <Items>
          {display === 'Metric' && (
            <>
              <Setting label="Headline value">
                <Select inline aria-label="What the number is" options={SUMMARIES} value={filter.metricSummary ?? 'total'} onChange={(value) => change({ metricSummary: value === 'total' ? undefined : value })} />
              </Setting>
              <Switch label="Show change" checked={filter.metricShowChange !== false} onChange={(on) => change({ metricShowChange: on ? undefined : false })} />
            </>
          )}
          {(hasAxes || isPie) && (
            <Switch label="Show values on series" checked={filter.showValuesOnSeries ?? false} onChange={(on) => change({ showValuesOnSeries: on || undefined })} />
          )}
          {isStacked && <Switch label="Show as % of total" checked={filter.showPercentStackView ?? false} onChange={(on) => change({ showPercentStackView: on || undefined })} />}
          {display === 'ActionsBarValue' && broken && (
            <Switch label="Stack breakdown values" checked={filter.stackBreakdownValues ?? false} onChange={(on) => change({ stackBreakdownValues: on || undefined })} />
          )}
          {isPie && (
            <>
              <Switch label="Show names on slices" checked={filter.showLabelsOnSeries ?? filter.showLegend !== true} onChange={(on) => change({ showLabelsOnSeries: on })} />
              {onVizOptions && <Switch label="Show total" checked={vizOptions?.hideAggregation !== true} onChange={(on) => onVizOptions({ hideAggregation: !on })} />}
            </>
          )}
          {(hasAxes || HAS_LEGEND.includes(display)) && <Drawing filter={filter} hasLines={false} canHide onChange={change} />}
          {display === 'BoxPlot' && (
            <Switch label="Exclude outliers" checked={filter.excludeBoxPlotOutliers !== false} onChange={(on) => change({ excludeBoxPlotOutliers: on ? undefined : false })} />
          )}
          {hasAxes && (
            <>
              <Notes filter={filter} onChange={change} />
              {filter.showAnnotations !== false && (
                <Setting label="Annotation style">
                  <Select inline aria-label="Annotation style" options={NOTE_STYLES} value={filter.annotationsStyle ?? 'markers'} onChange={(value) => change({ annotationsStyle: value === 'markers' ? undefined : value })} />
                </Setting>
              )}
            </>
          )}
          <Setting label="Unit">
            <Select inline aria-label="Format of values" options={FORMATS} value={filter.aggregationAxisFormat ?? 'numeric'} onChange={(aggregationAxisFormat) => change({ aggregationAxisFormat })} />
          </Setting>
          <Setting label="Prefix and postfix">
            <Narrow label="Text before values" placeholder="Before" value={filter.aggregationAxisPrefix} onChange={(aggregationAxisPrefix) => change({ aggregationAxisPrefix })} />
            <Narrow label="Text after values" placeholder="After" value={filter.aggregationAxisPostfix} onChange={(aggregationAxisPostfix) => change({ aggregationAxisPostfix })} />
          </Setting>
          <Setting label="Decimal places">
            <NumberBox label="Decimals" optional min={0} max={10} placeholder="Auto" value={filter.decimalPlaces} onChange={(decimalPlaces) => change({ decimalPlaces })} />
          </Setting>
          <Setting label="At least">
            <NumberBox label="Fewest decimals" optional min={0} max={10} placeholder="Auto" value={filter.minDecimalPlaces} onChange={(minDecimalPlaces) => change({ minDecimalPlaces })} />
          </Setting>
          {Array.isArray(results) && !WITHOUT_LOOKS.includes(display) && <ResultLooks query={query} onChange={onChange} results={results as TrendResult[]} />}
        </Items>
      ),
    },
  ]
  if (!hasAxes) return tabs
  tabs.push({
    value: 'axes',
    label: 'Axes',
    content: (
      <Items>
        <Heading>X-axis</Heading>
        <Setting label="Label">
          <Narrow label="Name of the horizontal axis" placeholder="None" value={filter.xAxisLabel} onChange={(xAxisLabel) => change({ xAxisLabel })} />
        </Setting>
        <Heading>Y-axis</Heading>
        <Setting label="Label">
          <Narrow label="Name of the vertical axis" placeholder="None" value={filter.yAxisLabel} onChange={(yAxisLabel) => change({ yAxisLabel })} />
        </Setting>
        {hasRange && !fromZero && (
          <Setting label="Minimum">
            <NumberBox label="Lowest value of the axis" optional whole={false} placeholder="Auto" value={filter.yAxisMin} onChange={(yAxisMin) => change({ yAxisMin })} />
          </Setting>
        )}
        {hasRange && (
          <>
            <Setting label="Maximum">
              <NumberBox label="Highest value of the axis" optional whole={false} placeholder="Auto" value={filter.yAxisMax} onChange={(yAxisMax) => change({ yAxisMax })} />
            </Setting>
            <Switch label="Begin at zero" checked={fromZero} onChange={(on) => change({ yAxisStartAtZero: on ? undefined : false })} />
          </>
        )}
        {!isStacked && (
          <>
            <Switch label="Show multiple Y-axes" hint="Results of other sizes get an axis of their own." checked={filter.showMultipleYAxes ?? false} onChange={(on) => change({ showMultipleYAxes: on || undefined })} />
            <Setting label="Scale">
              <Select inline aria-label="Scale" options={SCALES} value={isLog ? 'log10' : 'linear'} onChange={(scale) => change({ yAxisScaleType: scale === 'log10' ? scale : undefined })} />
            </Setting>
          </>
        )}
      </Items>
    ),
  })
  tabs.push({
    value: 'lines',
    label: 'Lines',
    content: (
      <Items>
        {!display.includes('Bar') && <LineStyle filter={filter} smooth={smooth} onChange={change} />}
        {smoothing && (
          <Setting label="Smoothing">
            <Select
              inline
              aria-label="Smoothing"
              options={[{ value: '1', label: 'No smoothing' }, ...smoothing]}
              value={String(filter.smoothingIntervals ?? 1)}
              onChange={(value) => change({ smoothingIntervals: value === '1' ? undefined : Number(value) })}
            />
          </Setting>
        )}
        <Heading>Overlays</Heading>
        {isLines && !isLog && (
          <>
            <Switch label="Show trend lines" checked={filter.showTrendLines ?? false} onChange={(on) => change({ showTrendLines: on || undefined })} />
            <Switch label="Show moving average" checked={filter.showMovingAverage ?? false} onChange={(on) => change({ showMovingAverage: on || undefined })} />
            {filter.showMovingAverage && (
              <Setting label="Average of">
                <NumberBox label="Periods of the moving average" min={2} max={100} value={movingAverageOf(query)} onChange={(movingAverageIntervals) => change({ movingAverageIntervals })} />
                <span className="text-muted">periods</span>
              </Setting>
            )}
            <Switch label="Show confidence intervals" checked={filter.showConfidenceIntervals ?? false} onChange={(on) => change({ showConfidenceIntervals: on || undefined })} />
            {filter.showConfidenceIntervals && (
              <Setting label="Confidence level">
                <NumberBox label="Confidence in percent" whole={false} min={1} max={99.9} value={filter.confidenceLevel ?? CONFIDENCE} onChange={(confidenceLevel) => change({ confidenceLevel })} />
                <span className="text-muted">%</span>
              </Setting>
            )}
          </>
        )}
        <Switch label="Show alert threshold lines" checked={filter.showAlertThresholdLines ?? false} onChange={(on) => change({ showAlertThresholdLines: on || undefined })} />
      </Items>
    ),
  })
  return tabs
}

function Narrow({ label, placeholder, value, onChange }: { label: string; placeholder: string; value: string | undefined; onChange: (value: string | undefined) => void }) {
  return (
    <div className="w-24">
      <Input aria-label={label} placeholder={placeholder} value={value ?? ''} onValueChange={(text) => onChange(text || undefined)} />
    </div>
  )
}

function FunnelOptions({ query, onChange, results }: EditorProps) {
  const filter = query.funnelsFilter ?? {}
  const change = (next: Partial<FunnelsFilter>) => onChange({ ...query, funnelsFilter: without({ ...filter, ...next }) })
  const isTrends = filter.funnelVizType === 'trends'
  const broken = Object.keys(query.breakdownFilter ?? {}).length > 0
  return (
    <Items>
      {!isTrends && (
        <Switch label="Show summary on dashboards" hint="The total conversion as a line of text." checked={filter.showSummaryOnDashboards === true} onChange={(on) => change({ showSummaryOnDashboards: on || undefined })} />
      )}
      {isTrends && (
        <>
          <Switch label="Show values on series" checked={filter.showValuesOnSeries ?? false} onChange={(on) => change({ showValuesOnSeries: on || undefined })} />
          <Switch
            label="Hide incomplete periods"
            hint="Leaves out periods in which people can still convert."
            checked={filter.hideIncompleteConversionWindowPeriods === true}
            onChange={(on) => change({ hideIncompleteConversionWindowPeriods: on || undefined })}
          />
          <Drawing filter={filter} hasLines canHide onChange={change} />
          <Notes filter={filter} onChange={change} />
          <Switch label="Show trend lines" checked={filter.showTrendLines ?? false} onChange={(on) => change({ showTrendLines: on || undefined })} />
        </>
      )}
      {!isTrends && broken && <Drawing filter={filter} hasLines={false} canHide onChange={change} />}
      {broken && Array.isArray(results) && filter.funnelVizType !== 'time_to_convert' && <FunnelLooks query={query} onChange={onChange} results={results as FunnelStepsResult} />}
    </Items>
  )
}

const ALL_PERIODS = 'all'

function RetentionLooks({ query, onChange }: EditorProps) {
  const filter = query.retentionFilter ?? {}
  const change = (next: Partial<RetentionFilter>) => onChange({ ...query, retentionFilter: without({ ...filter, ...next }) })
  const isLines = filter.display === 'ActionsLineGraph'
  const curve = (filter.chartStyle as { curve?: string } | null | undefined)?.curve
  return (
    <Items>
      <Setting label="On dashboards">
        <Select inline aria-label="View of retention on dashboards" options={ON_DASHBOARDS} value={filter.dashboardDisplay ?? 'table_only'} onChange={(value) => change({ dashboardDisplay: value === 'table_only' ? undefined : value })} />
      </Setting>
      <Setting label="Cohort labels start at">
        <Select
          inline
          aria-label="Number of the first period"
          options={[0, 1].map((n) => ({ value: String(n), label: `${filter.period ?? 'Day'} ${n}` }))}
          value={String(filter.cohortLabelStartIndex ?? 0)}
          onChange={(value) => change({ cohortLabelStartIndex: Number(value) || undefined })}
        />
      </Setting>
      {isLines && (
        <>
          <Setting label="Show">
            <Select
              inline
              aria-label="Periods in the chart"
              options={[{ value: ALL_PERIODS, label: 'All periods' }, ...periodNames(filter).map((label, index) => ({ value: String(index), label: `Only ${label}` }))]}
              value={String(filter.selectedInterval ?? ALL_PERIODS)}
              onChange={(value) => change({ selectedInterval: value === ALL_PERIODS ? undefined : Number(value) })}
            />
          </Setting>
          <LineStyle filter={{ chartStyle: { curve } }} smooth={curve !== 'linear'} onChange={({ chartStyle }) => change({ chartStyle: { ...(filter.chartStyle as object | undefined), ...chartStyle } })} />
          {typeof filter.selectedInterval !== 'number' && Object.keys(query.breakdownFilter ?? {}).length === 0 && (
            <Switch label="Show mean line" checked={filter.showMeanLine ?? false} onChange={(on) => change({ showMeanLine: on || undefined })} />
          )}
          <Switch label="Show trend lines" checked={filter.showTrendLines ?? false} onChange={(on) => change({ showTrendLines: on || undefined })} />
        </>
      )}
    </Items>
  )
}

function StickinessLooks({ query, onChange, results }: EditorProps) {
  const filter = query.stickinessFilter ?? {}
  const change = (next: Partial<StickinessFilter>) => onChange({ ...query, stickinessFilter: without({ ...filter, ...next }) })
  const isTable = filter.display === 'ActionsTable'
  const isLines = !isTable && !filter.display?.includes('Bar')
  if (isTable) return <p className="text-muted">A table has no more options.</p>
  return (
    <Items>
      <Switch label="Show values on series" checked={filter.showValuesOnSeries ?? false} onChange={(on) => change({ showValuesOnSeries: on || undefined })} />
      <Drawing filter={filter} hasLines={isLines} canHide onChange={change} />
      {filter.display !== 'ActionsAreaGraph' && <Switch label="Show multiple Y-axes" checked={filter.showMultipleYAxes ?? false} onChange={(on) => change({ showMultipleYAxes: on || undefined })} />}
      {Array.isArray(results) && <ResultLooks query={query} onChange={onChange} results={results as TrendResult[]} />}
    </Items>
  )
}

function LifecycleLooks({ query, onChange }: EditorProps) {
  const filter = query.lifecycleFilter ?? {}
  const change = (next: Partial<LifecycleFilter>) => onChange({ ...query, lifecycleFilter: without({ ...filter, ...next }) })
  return (
    <Items>
      <Switch label="Stack bars" checked={filter.stacked !== false} onChange={(on) => change({ stacked: on ? undefined : false })} />
      <Switch label="Show values on series" checked={filter.showValuesOnSeries === true} onChange={(on) => change({ showValuesOnSeries: on || undefined })} />
      <Switch label="Show percentages on series" checked={filter.showPercentagesOnSeries === true} onChange={(on) => change({ showPercentagesOnSeries: on || undefined })} />
      <Drawing filter={filter} hasLines={false} canHide onChange={change} />
    </Items>
  )
}
