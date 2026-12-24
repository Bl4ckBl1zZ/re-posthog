import { ChartLine, ExternalLink, Settings, Table2 } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'

import { type QueryAnswer, type QueryRun, useQueryRun } from '@/api/query'
import { useCurrentProject, useTeamId } from '@/app/session'
import { BREAKDOWN_NULL, BREAKDOWN_OTHER, ChartIcons, PlacesCredit, TimeSeriesChart, type TrendResult, WorldMap } from '@/charts'
import { Button, IconButton, LinkButton } from '@/components/button'
import { QueryView } from '@/components/query-view'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { WithIcon } from '@/components/value-icon'
import { newInsightLink } from '@/features/insights/links'
import { cx } from '@/lib/cx'

import { chartInterval, common, graphOf, isCompared, type Pair } from './api'
import { type Breakdown, FRUSTRATION, NOT_SET, pictureOf, showValue } from './breakdowns'
import { Change } from './change'
import { type TileTable, useExported, type Value } from './exports'
import { LargeView } from './large-view'
import { RowLinks } from './row-links'
import type { WebSearch } from './search'
import { changeSort, MEASURES, orderBy, sortOf } from './sorting'
import { CopyTable, InsightLink, MoreButton, TileTabs, WebTile } from './tile'
import { isOn } from './toggle'
import { useWebState } from './use-search'
import { ValueName } from './value-name'
import { WhenSeen } from './when-seen'

interface Row {
  value: unknown
  numbers: Record<string, Pair>
  share: number | null
}
type Results = unknown[][]

/** Rows by the names of their columns, since every breakdown has other ones. */
function readRows({ columns, results }: Pick<QueryAnswer<Results>, 'columns' | 'results'>): { names: string[]; rows: Row[] } {
  const keys = (columns ?? []).map((name) => name.replace('context.columns.', ''))
  const names = keys.filter((key) => Object.hasOwn(MEASURES, key))
  const share = keys.indexOf('ui_fill_fraction')
  const rows = results.map((row) => ({
    value: row[0],
    numbers: Object.fromEntries(names.map((name) => [name, row[keys.indexOf(name)] as Pair])),
    share: share < 0 ? null : (row[share] as number | null),
  }))
  return { names, rows }
}

/** What people copy: names as they are shown, and raw numbers. */
export function tableOf(breakdown: Breakdown, answer: Pick<QueryAnswer<Results>, 'columns' | 'results'>, compared: boolean): TileTable {
  const { names, rows } = readRows(answer)
  const label = (name: string) => MEASURES[name]!.label
  return {
    columns: [breakdown.name, ...names.flatMap((name) => (compared ? [`${label(name)} (current)`, `${label(name)} (previous)`] : [label(name)]))],
    rows: rows.map(({ value, numbers }) => [
      showValue(breakdown.id, value),
      ...names.flatMap((name): Value[] => {
        const [now, before] = numbers[name] ?? [null, null]
        return compared ? [now, before] : [now]
      }),
    ]),
  }
}

function useBreakdown(breakdown: Breakdown, search: WebSearch, limit: number): QueryRun<Results> {
  const teamId = useTeamId()
  const { id, withBounces, withTime } = breakdown
  const query = {
    ...common(search),
    ...(id === 'ExternalClicks'
      ? { kind: 'WebExternalClicksTableQuery', stripQueryParams: true }
      : {
          kind: 'WebStatsTableQuery',
          breakdownBy: id === 'Map' ? 'Country' : id,
          includeBounceRate: withBounces ?? false,
          includeAvgTimeOnPage: withTime ?? false,
        }),
    ...(id !== 'Map' && orderBy(sortOf(search))),
    limit,
  }
  return useQueryRun<Results>(teamId, { query })
}

/** An address of another site, or of this one in full. */
const isAddress = (value: unknown): value is string => typeof value === 'string' && /^https?:\/\//.test(value)

type Place = 'pages' | 'sources' | 'devices' | 'places'

/** Opens a tab. A key that is only known as one of several is any text for TypeScript. */
function tabOf(place: Place, id: string): Partial<WebSearch> {
  const tab: Partial<Record<Place, string>> = {}
  tab[place] = id
  return tab
}

interface ContentProps {
  breakdown: Breakdown
  /** What the page is filtered by, or for a report the page that it is about. */
  search: WebSearch
  /** The key in the address of the tab, to open the next one after a click. */
  place?: Place | undefined
  /** Rows only show something, and cannot be pressed. */
  isFixed?: boolean | undefined
  onTable: (table: TileTable | null) => void
}

/** The table of a breakdown. `isLarge`: in a dialog, with as many rows as somebody wants. */
export function BreakdownTable({ breakdown, search, place, isFixed = false, isLarge = false, onTable }: ContentProps & { isLarge?: boolean }) {
  const { change, drill } = useWebState()
  const [limit, setLimit] = useState(isLarge ? 50 : 10)
  const run = useBreakdown(breakdown, search, limit)
  const sort = sortOf(search)
  const compared = isCompared(search)
  const { data } = run
  const table = useMemo(() => (data ? tableOf(breakdown, data, compared) : null), [breakdown, data, compared])
  useTold(table, onTable)
  const clean = search.clean ?? true
  const toDrill = isFixed ? undefined : breakdown.drill
  const press = ({ value }: Row) => {
    if (!toDrill) return
    const next = place && breakdown.next && value !== null ? tabOf(place, breakdown.next) : {}
    drill(toDrill(value, clean), next)
  }
  return (
    <QueryView run={run} minHeight="24rem">
      {(answer) => {
        const { names, rows } = readRows(answer)
        const columns: Column<Row>[] = [
          {
            id: 'value',
            header: breakdown.name,
            cell: ({ value, share }) => {
              const text = showValue(breakdown.id, value)
              const isActive = toDrill !== undefined && toDrill(value, clean).filters.every((filter) => isOn(search.filters ?? [], filter))
              return (
                <span className="relative flex min-w-32 items-center gap-1.5">
                  <span
                    aria-hidden
                    className="absolute -inset-y-0.5 -left-1.5 rounded-sm bg-accent-soft"
                    style={{ width: `${Math.min(100, (share ?? 0) * 100)}%` }}
                  />
                  {toDrill ? (
                    <button
                      type="button"
                      title="Filter by this value"
                      aria-pressed={isActive}
                      className={cx('relative min-w-0 rounded-sm text-left wrap-anywhere hover:underline', isActive && 'font-semibold')}
                      onClick={() => press({ value, share, numbers: {} })}
                    >
                      <ValueName breakdown={breakdown.id} value={value} />
                    </button>
                  ) : (
                    <span className="relative wrap-anywhere">
                      <ValueName breakdown={breakdown.id} value={value} />
                    </span>
                  )}
                  {isAddress(value) && (
                    <a href={value} target="_blank" rel="noopener noreferrer" aria-label={`Open ${text}`} className="relative shrink-0 text-muted hover:text-text">
                      <ExternalLink size={12} aria-hidden />
                    </a>
                  )}
                </span>
              )
            },
          },
          ...names.map((name): Column<Row> => {
            const { label, show, moreIsBad = false } = MEASURES[name]!
            return {
              id: name,
              header: label,
              align: 'right',
              belowOnPhone: name !== names[0],
              sortValue: ({ numbers }) => numbers[name]?.[0],
              cell: ({ numbers }) => {
                const [now, before] = numbers[name] ?? [null, null]
                return (
                  <span className="inline-flex items-baseline gap-1.5">
                    <Change now={now} before={before} moreIsBad={moreIsBad} />
                    <span className="whitespace-nowrap">{now === null ? '–' : show(now)}</span>
                  </span>
                )
              },
            }
          }),
          ...(breakdown.drill && !isFixed
            ? [
                {
                  id: 'links',
                  header: 'Go to',
                  hideHeader: true,
                  align: 'right' as const,
                  cell: ({ value }: Row) => (
                    <RowLinks
                      search={search}
                      row={breakdown.drill!(value, clean)}
                      name={showValue(breakdown.id, value)}
                      withErrors={breakdown.id === 'Page' || breakdown.id === FRUSTRATION.id}
                    />
                  ),
                },
              ]
            : []),
        ]
        return (
          <>
            <DataTable
              label={breakdown.title}
              columns={columns}
              rows={rows}
              rowKey={({ value }) => JSON.stringify(value)}
              sort={sort}
              onSortChange={changeSort(sort, change)}
              {...(toDrill && { onRowClick: press })}
              empty={<EmptyState title="Nothing in this time">Try a longer time range or fewer filters.</EmptyState>}
            />
            {isLarge && answer.hasMore && (
              <div className="border-t border-line px-4 py-2">
                <Button size="sm" loading={run.isRunning} onClick={() => setLimit(limit + 50)}>
                  Load more
                </Button>
              </div>
            )}
          </>
        )
      }}
    </QueryView>
  )
}

const iconsOf = (breakdown: Breakdown) => (value: unknown) => {
  const picture = pictureOf(breakdown.id, value)
  return picture && <WithIcon {...picture}>{null}</WithIcon>
}

function CountryMap({ breakdown, search, place, onTable }: ContentProps) {
  const { drill } = useWebState()
  const run = useBreakdown(breakdown, search, 300)
  const compared = isCompared(search)
  const { data } = run
  const table = useMemo(() => (data ? tableOf(breakdown, data, compared) : null), [breakdown, data, compared])
  useTold(table, onTable)
  // Someone who looks at one country already stays on the map to add a second one.
  const hasCountry = search.filters?.some(({ key }) => key === '$geoip_country_code') ?? false
  return (
    <QueryView run={run} minHeight="24rem">
      {({ results }) => (
        <div className="p-4">
          <ChartIcons value={iconsOf(breakdown)}>
            <WorldMap
              title="Visitors by country"
              results={results.map(([code, visitors]) => {
                const [now] = visitors as Pair
                return { label: showValue('Country', code), breakdown_value: code as string | null, count: now ?? 0, data: [], days: [] }
              })}
              onPointClick={({ result }) => {
                const code = result.breakdown_value
                if (typeof code !== 'string' || !breakdown.drill) return
                drill(breakdown.drill(code, false), place && !hasCountry && breakdown.next ? tabOf(place, breakdown.next) : {})
              }}
            />
          </ChartIcons>
        </div>
      )}
    </QueryView>
  )
}

/** Visitors over time for each of the most common values. */
function BreakdownGraph({ breakdown, search, onTable }: ContentProps) {
  const { team } = useCurrentProject()
  const run = useQueryRun<TrendResult[]>(team.id, { query: graphOf(breakdown, search) })
  const { data } = run
  const table = useMemo(() => (data ? seriesTable(data.results) : null), [data])
  useTold(table, onTable)
  return (
    <QueryView run={run} minHeight="24rem">
      {({ results, last_refresh }) =>
        results.length === 0 ? (
          <EmptyState title="Nothing in this time">Try a longer time range or fewer filters.</EmptyState>
        ) : (
          <div className="p-4">
            <ChartIcons value={iconsOf(breakdown)}>
              <TimeSeriesChart
                title={`${breakdown.title} over time`}
                results={results.map((result) => ({ ...result, label: nameOf(breakdown, result) }))}
                interval={chartInterval(search)}
                timezone={team.timezone}
                computedAt={last_refresh}
                height={320}
              />
            </ChartIcons>
          </div>
        )
      }
    </QueryView>
  )
}

const nameOf = ({ id }: Breakdown, { breakdown_value: value, label }: TrendResult): string =>
  value === BREAKDOWN_NULL ? NOT_SET : value === BREAKDOWN_OTHER ? 'Other' : typeof value === 'string' ? showValue(id, value) : label

/** A chart as a table: one row for each period. */
export function seriesTable(results: readonly TrendResult[]): TileTable {
  const names = results.map(({ label, compare_label }) => (compare_label ? `${label} (${compare_label})` : label))
  return {
    columns: ['Date', ...names],
    rows: (results[0]?.days ?? []).map((day, index) => [day, ...results.map(({ data }) => data[index] ?? null)]),
  }
}

/** Tells the tile what its buttons can copy. `onTable` must be the setter of a state, which is always the same. */
export function useTold(table: TileTable | null, onTable: (table: TileTable | null) => void) {
  useEffect(() => onTable(table), [table, onTable])
}

export function BreakdownContent(props: ContentProps & { asGraph?: boolean; isLarge?: boolean }) {
  const { asGraph = false, isLarge = false, ...content } = props
  const { breakdown } = props
  return (
    <>
      {breakdown.id === 'Map' ? (
        <CountryMap {...content} />
      ) : asGraph && breakdown.property ? (
        <BreakdownGraph {...content} />
      ) : (
        <BreakdownTable key={breakdown.id} {...content} isLarge={isLarge} />
      )}
      {['Country', 'Region', 'City'].includes(breakdown.id) && (
        <p className="px-4 py-2 text-xs text-muted">
          <PlacesCredit />
        </p>
      )}
    </>
  )
}

/** The same question for the editor of insights, which can show it in every other way. */
export function insightOf(breakdown: Breakdown, search: WebSearch) {
  const { compareFilter: _, ...query } = graphOf(breakdown, search)
  if (breakdown.id === FRUSTRATION.id) {
    const series = ['$rageclick', '$dead_click', '$exception'].map((event) => ({ kind: 'EventsNode', event, name: event, math: 'total' }))
    return { ...query, series, trendsFilter: { display: 'ActionsTable' } }
  }
  if (breakdown.id === 'Map') return { ...query, trendsFilter: { display: 'WorldMap' } }
  return breakdown.property ? { ...query, trendsFilter: { display: 'ActionsBarValue' } } : null
}

interface BreakdownTileProps {
  /** The key of the tab in the address. */
  place: Place
  label: string
  choices: readonly Breakdown[]
  splits?: readonly number[]
  /** Can show lines instead of the table. */
  withGraph?: boolean
  className?: string
}

/** One tile for breakdowns of one kind. */
export function BreakdownTile({ place, label, choices, splits, withGraph = false, className }: BreakdownTileProps) {
  const teamId = useTeamId()
  const { search, change } = useWebState()
  const [table, setTable] = useState<TileTable | null>(null)
  const [isLarge, setLarge] = useState(false)
  const breakdown = choices.find(({ id }) => id === search[place]) ?? choices[0]!
  const graphs = search.graphs?.split(',') ?? []
  const asGraph = withGraph && graphs.includes(place)
  useExported(breakdown.title, table)
  const query = asGraph && breakdown.property ? graphOf(breakdown, search) : insightOf(breakdown, search)
  const insight = query ? newInsightLink(teamId, query, { name: breakdown.title }) : undefined
  const show = (graph: boolean) => {
    const rest = graphs.filter((one) => one !== place)
    change({ graphs: (graph ? [...rest, place] : rest).join(',') || undefined })
  }
  return (
    <WebTile
      title={breakdown.title}
      {...(breakdown.about && { about: breakdown.about })}
      {...(className !== undefined && { className })}
      tabs={
        <>
          {withGraph && (
            <span role="group" aria-label={`${label} as`} className="inline-flex">
              <IconButton
                size="sm"
                label="Show as table"
                aria-pressed={!asGraph}
                variant={asGraph ? 'ghost' : 'secondary'}
                icon={<Table2 size={14} aria-hidden />}
                onClick={() => show(false)}
              />
              <IconButton
                size="sm"
                label="Show as graph"
                aria-pressed={asGraph}
                variant={asGraph ? 'secondary' : 'ghost'}
                icon={<ChartLine size={14} aria-hidden />}
                onClick={() => show(true)}
              />
            </span>
          )}
          <TileTabs label={`${label} by`} options={choices} value={breakdown.id} onChange={(id) => change(tabOf(place, id))} {...(splits && { splits })} />
        </>
      }
      buttons={
        <>
          {breakdown.settings && (
            <LinkButton size="sm" icon={<Settings size={14} aria-hidden />} to="/project/$teamId/settings/web-analytics" params={{ teamId }} hash={breakdown.settings.hash}>
              {breakdown.settings.label}
            </LinkButton>
          )}
          <CopyTable title={breakdown.title} table={table} />
          {insight !== undefined && <InsightLink href={insight} />}
          {breakdown.id !== 'Map' && <MoreButton title={breakdown.title} onClick={() => setLarge(true)} />}
        </>
      }
    >
      <WhenSeen>
        <BreakdownContent breakdown={breakdown} search={search} place={place} asGraph={asGraph} onTable={setTable} />
      </WhenSeen>
      {isLarge && (
        <LargeView title={breakdown.title} insight={insight} onClose={() => setLarge(false)}>
          {(onTable) => <BreakdownContent isLarge breakdown={breakdown} search={search} place={place} asGraph={asGraph} onTable={onTable} />}
        </LargeView>
      )}
    </WebTile>
  )
}

/** One breakdown without tabs. */
export function SingleTile({ breakdown, search, isFixed = false, className }: { breakdown: Breakdown; search: WebSearch; isFixed?: boolean; className?: string }) {
  const teamId = useTeamId()
  const [table, setTable] = useState<TileTable | null>(null)
  const [isLarge, setLarge] = useState(false)
  useExported(breakdown.title, table)
  const query = insightOf(breakdown, search)
  const insight = query ? newInsightLink(teamId, query, { name: breakdown.title }) : undefined
  const content = { breakdown, search, isFixed }
  return (
    <WebTile
      title={breakdown.title}
      {...(breakdown.about && { about: breakdown.about })}
      {...(className !== undefined && { className })}
      buttons={
        <>
          <CopyTable title={breakdown.title} table={table} />
          {insight !== undefined && <InsightLink href={insight} />}
          <MoreButton title={breakdown.title} onClick={() => setLarge(true)} />
        </>
      }
    >
      <WhenSeen>
        <BreakdownContent {...content} onTable={setTable} />
      </WhenSeen>
      {isLarge && (
        <LargeView title={breakdown.title} withFilters={!isFixed} insight={insight} onClose={() => setLarge(false)}>
          {(onTable) => <BreakdownContent isLarge {...content} onTable={onTable} />}
        </LargeView>
      )}
    </WebTile>
  )
}
