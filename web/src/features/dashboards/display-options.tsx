import type { QueryNode } from '@/api/query'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field } from '@/components/field'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { DISPLAYS, displayOf, type InsightQuery, isInsightQuery, sourceOf, withDisplay, withSource } from '@/features/insights/query'

import type { TileInsight } from './api'
import { insightName } from './names'

/** Kinds that have something to choose. */
const FILTERS = {
  TrendsQuery: 'trendsFilter',
  FunnelsQuery: 'funnelsFilter',
  RetentionQuery: 'retentionFilter',
  StickinessQuery: 'stickinessFilter',
  LifecycleQuery: 'lifecycleFilter',
} as const
type WithOptions = keyof typeof FILTERS

export const hasDisplayOptions = (query: QueryNode) => Object.hasOwn(FILTERS, sourceOf(query).kind)

type Settings = Record<string, unknown>
const settingsOf = (query: InsightQuery): Settings => (query[FILTERS[query.kind as WithOptions]] as Settings | undefined) ?? {}

/** `undefined` takes a setting away, so that the usual one counts. */
export function withSettings(query: InsightQuery, change: Settings): InsightQuery {
  const next = Object.fromEntries(Object.entries({ ...settingsOf(query), ...change }).filter(([, value]) => value !== undefined))
  return { ...query, [FILTERS[query.kind as WithOptions]]: next }
}

interface Option {
  key: string
  label: string
  /** What counts without a choice. */
  usual?: boolean
}

const LEGEND: Option = { key: 'showLegend', label: 'Show the legend', usual: true }
const VALUES: Option = { key: 'showValuesOnSeries', label: 'Show values on the series' }
const TREND_LINES: Option = { key: 'showTrendLines', label: 'Show trend lines' }

/** Without a legend only if somebody said so. PostHog leaves it out until somebody turns it on. */
export const hidesLegend = (query: QueryNode): boolean => {
  const source = sourceOf(query)
  return isInsightQuery(source) && source.kind === 'TrendsQuery' && source.trendsFilter?.showLegend === false
}

function optionsOf(query: InsightQuery): Option[] {
  switch (query.kind) {
    case 'TrendsQuery': {
      const display = displayOf(query)
      const isNumber = display === 'BoldNumber' || display === 'Metric' || display === 'ActionsTable'
      if (isNumber) return []
      const isTime = DISPLAYS.some(({ value, group }) => value === display && group === 'time')
      const isStacked = display === 'ActionsBar' || display === 'ActionsAreaGraph'
      return [
        LEGEND,
        VALUES,
        ...(isStacked ? [{ key: 'showPercentStackView', label: 'Show as parts of 100%' }] : []),
        ...(isTime ? [TREND_LINES, { key: 'showMovingAverage', label: 'Show the moving average' }, { key: 'showConfidenceIntervals', label: 'Show confidence intervals' }] : []),
        ...(isTime ? [{ key: 'yAxisStartAtZero', label: 'Start the axis at zero', usual: true }] : []),
        ...(isTime ? [{ key: 'showAnnotations', label: 'Show annotations', usual: true }] : []),
      ]
    }
    case 'FunnelsQuery':
      return query.funnelsFilter?.funnelVizType === 'trends'
        ? [VALUES, TREND_LINES, { key: 'showAnnotations', label: 'Show annotations', usual: true }]
        : [{ key: 'showSummaryOnDashboards', label: 'Show the total conversion as text' }]
    case 'RetentionQuery':
      return [{ key: 'showMeanLine', label: 'Show the mean as a line' }, TREND_LINES]
    case 'StickinessQuery':
      return [VALUES]
    case 'LifecycleQuery':
      return [VALUES, { key: 'stacked', label: 'Stack the bars', usual: true }]
    default:
      return []
  }
}

/** What people choose from most, in one list. A stored one that is not here stays in it. */
function Look({ query, onChange }: { query: InsightQuery; onChange: (query: InsightQuery) => void }) {
  const settings = settingsOf(query)
  if (query.kind === 'TrendsQuery') {
    const display = displayOf(query)
    const options = DISPLAYS.map(({ value, label }): { value: string; label: string } => ({ value, label }))
    return (
      <Field label="Chart type">
        <Select
          value={display}
          options={options.some(({ value }) => value === display) ? options : [...options, { value: display, label: display }]}
          onChange={(next) => onChange(withDisplay(query, next))}
        />
      </Field>
    )
  }
  const choice = (label: string, key: string, usual: string, options: { value: string; label: string }[]) => (
    <Field label={label}>
      <Select value={typeof settings[key] === 'string' ? settings[key] : usual} options={options} onChange={(next) => onChange(withSettings(query, { [key]: next }))} />
    </Field>
  )
  if (query.kind === 'FunnelsQuery' && settings.funnelVizType !== 'trends' && settings.funnelVizType !== 'time_to_convert') {
    return choice('Layout', 'layout', 'vertical', [
      { value: 'vertical', label: 'Left to right' },
      { value: 'horizontal', label: 'Top to bottom' },
    ])
  }
  if (query.kind === 'RetentionQuery') {
    return choice('On dashboards', 'dashboardDisplay', 'table_only', [
      { value: 'table_only', label: 'Only the table' },
      { value: 'graph_only', label: 'Only the graph' },
      { value: 'all', label: 'Graph and table' },
    ])
  }
  if (query.kind === 'StickinessQuery') {
    return choice('Chart type', 'display', 'ActionsLineGraph', [
      { value: 'ActionsLineGraph', label: 'Line chart' },
      { value: 'ActionsBar', label: 'Bar chart' },
    ])
  }
  return null
}

interface DisplayDialogProps {
  insight: TileInsight
  onClose: () => void
  pending: boolean
  error: Error | null
  /** Saves the insight, so all dashboards with it look like this. */
  onChange: (query: QueryNode) => void
}

/** How an insight is drawn, changed on the dashboard. Every change is saved at once. */
export function DisplayDialog({ insight, onClose, pending, error, onChange }: DisplayDialogProps) {
  const source = sourceOf(insight.query)
  if (!isInsightQuery(source)) return null
  const settings = settingsOf(source)
  const save = (next: InsightQuery) => onChange(withSource(insight.query, next))
  return (
    <Dialog open size="sm" onOpenChange={(open) => !open && onClose()} title="Display options" description={`${insightName(insight)}. This changes the insight itself, everywhere it is shown.`}>
      <div className="flex flex-col gap-4" aria-busy={pending}>
        {error && <Banner tone="danger">{error.message}</Banner>}
        <Look query={source} onChange={save} />
        {optionsOf(source).map(({ key, label, usual = false }) => (
          <Switch
            key={key}
            label={label}
            checked={typeof settings[key] === 'boolean' ? settings[key] : usual}
            onChange={(on) => save(withSettings(source, { [key]: on === usual ? undefined : on }))}
          />
        ))}
        <DialogActions>
          <Button onClick={onClose}>Done</Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
