import { type SeriesNode, isEditableSeries, isEventGroup, seriesName } from '@/components/series/series'
import { SeriesEditor } from '@/components/series/series-editor'
import { toGroups } from '@/components/property-filter/groups'
import { Select } from '@/components/select'
import { Checkbox } from '@/components/switch'
import { eventLabel } from '@/lib/labels'

import { BreakdownEditor, describeBreakdown } from './breakdown-editor'
import { describeGroups, InsightFilters } from './filter-groups'
import { Formulas } from './formulas'
import { Attribution, FunnelSettings, FunnelSteps } from './funnel-settings'
import { withPossibleInterval } from './interval'
import { type EditorProps, Goals, Labelled, NumberBox, Section, Setting } from './parts'
import { PathExclusions, PathSettings, PathSteps } from './path-settings'
import { displayOf, formulasOf, type GoalLine, type InsightQuery, isTotal, type RetentionEntity, without } from './query'
import { RetentionCondition, RetentionOptions } from './retention-settings'
import { SeriesOffers } from './save-as-action'
import { TestAccounts } from './test-accounts'

/** The events of an insight, so that pickers know which properties they have. */
export function eventNamesOf({ series = [], retentionFilter }: InsightQuery): string[] {
  const names = (nodes: readonly SeriesNode[]): (string | null)[] =>
    nodes.flatMap((node) => (isEventGroup(node) ? names(node.nodes) : isEditableSeries(node) && node.kind === 'EventsNode' ? [node.event] : []))
  const ofEntity = (entity: RetentionEntity | undefined) => (entity?.type === 'events' && typeof entity.id === 'string' ? [entity.id] : [])
  const all = [...names(series), ...ofEntity(retentionFilter?.targetEntity), ...ofEntity(retentionFilter?.returningEntity)]
  // With "all events" among them, no property can be left out.
  return all.includes(null) ? [] : [...new Set(all as string[])]
}

const describeSeries = (series: readonly SeriesNode[]): string => series.map((node) => eventLabel(seriesName(node))).join(', ')

/** Everything about what is counted. How it is shown is above the chart. */
export function QueryEditor(props: EditorProps) {
  const { teamId, query, onChange } = props
  const { kind } = query
  const series = query.series ?? []
  const change = (next: Partial<InsightQuery>) => onChange(without({ ...query, ...next }))
  const setSeries = (next: SeriesNode[]) => onChange(withPossibleInterval({ ...query, series: next }))
  const canBreakDown = kind === 'TrendsQuery' || kind === 'FunnelsQuery' || kind === 'RetentionQuery'
  const eventNames = eventNamesOf(query)
  const groups = toGroups(query.properties)
  const isTrendsLike = kind === 'TrendsQuery' || kind === 'StickinessQuery' || kind === 'LifecycleQuery'
  const goals = goalsOf(query)
  return (
    <div className="flex min-w-0 flex-col gap-3">
      {kind === 'RetentionQuery' && (
        <>
          <RetentionCondition {...props} />
          <RetentionOptions {...props} />
        </>
      )}
      {kind === 'FunnelsQuery' && <FunnelSteps {...props} />}
      {kind === 'PathsQuery' && <PathSteps {...props} />}
      {isTrendsLike && (
        <Section title="Series" summary={describeSeries(series)}>
          <SeriesEditor
            teamId={teamId}
            series={series}
            onChange={setSeries}
            canCombine={kind !== 'LifecycleQuery'}
            math={kind === 'TrendsQuery' ? 'trends' : kind === 'StickinessQuery' ? 'stickiness' : 'none'}
            {...(kind === 'LifecycleQuery' && { max: 1 })}
            addLabel="Add graph series"
          />
          <SeriesOffers teamId={teamId} series={series} onChange={setSeries} />
          {kind === 'TrendsQuery' && <Formulas {...props} />}
        </Section>
      )}
      {kind === 'FunnelsQuery' && <FunnelSettings {...props} />}
      {kind === 'PathsQuery' && <PathSettings {...props} />}
      <Section title="Filters" closed summary={[query.filterTestAccounts && 'No test users', describeGroups(groups)].filter(Boolean).join(', ') || undefined}>
        {kind === 'LifecycleQuery' && <LifecycleToggles {...props} />}
        {kind === 'StickinessQuery' && <StickinessCounting {...props} />}
        <InsightFilters groups={groups} eventNames={eventNames} onChange={(next) => change({ properties: next.values.length > 0 ? next : undefined })} />
        <TestAccounts teamId={teamId} checked={query.filterTestAccounts ?? false} onChange={(filterTestAccounts) => change({ filterTestAccounts })} />
      </Section>
      {canBreakDown && (
        <Section title="Breakdown" closed summary={describeBreakdown(query.breakdownFilter)}>
          <BreakdownEditor teamId={teamId} query={query} onChange={onChange} eventNames={eventNames} />
          {kind === 'FunnelsQuery' && <Attribution {...props} />}
        </Section>
      )}
      {kind === 'PathsQuery' && <PathExclusions {...props} />}
      {goals && (
        <Section title="Advanced options" closed summary={goals.lines.length > 0 ? (goals.lines.length === 1 ? '1 goal line' : `${goals.lines.length} goal lines`) : undefined}>
          <Labelled label="Goal lines">
            <Goals goals={goals.lines} onChange={(next) => onChange(goals.with(next.length > 0 ? next : undefined))} />
          </Labelled>
        </Section>
      )}
    </div>
  )
}

/** Goal lines, for charts that can have them. */
function goalsOf(query: InsightQuery): { lines: GoalLine[]; with: (lines: GoalLine[] | undefined) => InsightQuery } | null {
  switch (query.kind) {
    case 'TrendsQuery': {
      const display = displayOf(query)
      if (isTotal(display) || ['Metric', 'BoxPlot', 'TwoDimensionalHeatmap'].includes(display)) return null
      return { lines: query.trendsFilter?.goalLines ?? [], with: (goalLines) => ({ ...query, trendsFilter: without({ ...query.trendsFilter, goalLines }) }) }
    }
    case 'FunnelsQuery':
      if (query.funnelsFilter?.funnelVizType !== 'trends') return null
      return { lines: query.funnelsFilter.goalLines ?? [], with: (goalLines) => ({ ...query, funnelsFilter: without({ ...query.funnelsFilter, goalLines }) }) }
    case 'RetentionQuery':
      if (query.retentionFilter?.display !== 'ActionsLineGraph') return null
      return { lines: query.retentionFilter.goalLines ?? [], with: (goalLines) => ({ ...query, retentionFilter: without({ ...query.retentionFilter, goalLines }) }) }
    default:
      return null
  }
}

export const hasFormula = (query: InsightQuery): boolean => formulasOf(query.trendsFilter ?? {}).some(({ formula }) => formula.trim() !== '')

const CRITERIA = [
  { value: 'gte', label: 'at least' },
  { value: 'exact', label: 'exactly' },
  { value: 'lte', label: 'at most' },
]
const COMPUTED = [
  { value: 'non_cumulative', label: 'Non-cumulative', description: 'People who were active on exactly so many days.' },
  { value: 'cumulative', label: 'Cumulative', description: 'People who were active on so many days or more.' },
]

function StickinessCounting({ query, onChange }: EditorProps) {
  const filter = query.stickinessFilter ?? {}
  const change = (next: Partial<typeof filter>) => onChange({ ...query, stickinessFilter: without({ ...filter, ...next }) })
  const criteria = filter.stickinessCriteria ?? { operator: 'gte', value: 1 }
  return (
    <>
      <Labelled label="Stickiness criteria">
        <div className="flex flex-wrap items-center gap-2">
          <Select inline aria-label="How often in a period" options={CRITERIA} value={criteria.operator} onChange={(operator) => change({ stickinessCriteria: { ...criteria, operator } })} />
          <NumberBox label="Number of events" min={1} value={criteria.value} onChange={(value = 1) => change({ stickinessCriteria: { ...criteria, value } })} />
          <span className="text-muted">times per {query.interval ?? 'day'}</span>
        </div>
      </Labelled>
      <Setting label="Compute as">
        <Select
          inline
          aria-label="Compute as"
          options={COMPUTED}
          value={filter.computedAs === 'cumulative' ? 'cumulative' : 'non_cumulative'}
          onChange={(value) => change({ computedAs: value === 'cumulative' ? value : undefined })}
        />
      </Setting>
    </>
  )
}

const STATES = [
  { value: 'new', hint: 'Did it for the first time.' },
  { value: 'returning', hint: 'Did it in the period before as well.' },
  { value: 'resurrecting', hint: 'Did it earlier, but not in the period before.' },
  { value: 'dormant', hint: 'Did it in the period before, but not in this one.' },
]

function LifecycleToggles({ query, onChange }: EditorProps) {
  const all = STATES.map(({ value }) => value)
  const shown = query.lifecycleFilter?.toggledLifecycles ?? all
  const toggle = (state: string, on: boolean) => {
    const next = all.filter((item) => (item === state ? on : shown.includes(item)))
    const toggledLifecycles = next.length === all.length ? undefined : next
    onChange({ ...query, lifecycleFilter: without({ ...query.lifecycleFilter, toggledLifecycles }) })
  }
  return (
    <Labelled label="Lifecycle toggles">
      {STATES.map(({ value, hint }) => (
        <Checkbox key={value} label={`${value[0]!.toUpperCase()}${value.slice(1)}`} hint={hint} checked={shown.includes(value)} onChange={(on) => toggle(value, on)} />
      ))}
    </Labelled>
  )
}
