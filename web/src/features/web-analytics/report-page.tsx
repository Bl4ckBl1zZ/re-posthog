import { useQuery } from '@tanstack/react-query'
import { FileSearch, X } from 'lucide-react'
import { useMemo, useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useCurrentProject, useTeamId } from '@/app/session'
import { BarChart, BREAKDOWN_OTHER, TimeSeriesChart, type TrendResult } from '@/charts'
import { IconButton } from '@/components/button'
import { Combobox, type ComboboxOption } from '@/components/combobox'
import { QueryView } from '@/components/query-view'
import { EmptyState } from '@/components/states'
import { newInsightLink } from '@/features/insights/links'
import { environmentQuery } from '@/features/settings/api'
import { formatNumber } from '@/lib/format'
import { eventLabel } from '@/lib/labels'

import { chartInterval, hogql, trends, views } from './api'
import { seriesTable, SingleTile, useTold } from './breakdown-tile'
import { type Breakdown, DEVICES, PAGES, PLACES, SOURCES } from './breakdowns'
import { pathCleaner } from './clean-path'
import { type TileTable, useExported } from './exports'
import { WebFilterBar } from './filter-bar'
import { IntervalPicker } from './interval-picker'
import { readAddress, reportSearch, topEvents } from './report'
import type { WebSearch } from './search'
import { CopyTable, InsightLink, WebTile } from './tile'
import { useWebState } from './use-search'
import { WhenSeen } from './when-seen'

const pick = (from: readonly Breakdown[], id: string, change: Partial<Breakdown> = {}): Breakdown => ({ ...from.find((one) => one.id === id)!, ...change })

/** Each row of tiles, as the report shows them. */
const ROWS: { title: string; tiles: Breakdown[] }[] = [
  {
    title: 'Paths',
    tiles: [
      pick(PAGES, 'InitialPage', { about: 'On which pages the sessions began that came to this page.' }),
      pick(PAGES, 'ExitPage', { title: 'Exit paths', about: 'On which pages the sessions ended that came to this page.' }),
      pick(PAGES, 'PreviousPage', { about: 'What people saw before this page. For another page of yours it is the path, for other sites the address that they came from.' }),
    ],
  },
  {
    title: 'Traffic',
    tiles: [
      pick(SOURCES, 'InitialChannelType'),
      pick(SOURCES, 'InitialReferringDomain'),
      pick(PAGES, 'ExternalClicks', { title: 'Outbound clicks', about: 'Links to other sites that visitors press on this page.' }),
      ...['InitialUTMSource', 'InitialUTMMedium', 'InitialUTMCampaign', 'InitialUTMContent', 'InitialUTMTerm'].map((id) => pick(SOURCES, id)),
    ],
  },
  { title: 'Devices', tiles: ['DeviceType', 'Browser', 'OS'].map((id) => pick(DEVICES, id)) },
  { title: 'Geography', tiles: ['Country', 'Region', 'City', 'Timezone', 'Language'].map((id) => pick(PLACES, id)) },
]

const TOP_PAGES = `SELECT properties.$host AS host, properties.$pathname AS path, count() AS views FROM events
WHERE event = '$pageview' AND properties.$pathname != NULL AND {filters}
GROUP BY host, path ORDER BY views DESC, host, path LIMIT 1000`

type TopPage = [host: string | null, path: string, views: number]

/** Pages that become the same by cleaning are one. */
export function pageOptions(rows: readonly TopPage[], clean: (path: string) => string): ComboboxOption[] {
  const counts = new Map<string, number>()
  for (const [host, path, count] of rows) {
    const address = `${host ?? ''}${clean(path)}`
    counts.set(address, (counts.get(address) ?? 0) + count)
  }
  return [...counts]
    .sort(([, a], [, b]) => b - a)
    .map(([value, count]) => ({ value, label: value, description: `${formatNumber(count)} views` }))
}

function PagePicker() {
  const teamId = useTeamId()
  const { search, change } = useWebState()
  const [text, setText] = useState('')
  const settings = useQuery(environmentQuery(teamId))
  const { domain, from, to, external, url } = search
  const run = useQueryRun<TopPage[]>(teamId, { query: hogql('top pages', TOP_PAGES, { domain, from, to, external }) })
  const rules = settings.data?.path_cleaning_filters
  const isClean = search.clean ?? true
  const { data } = run
  const options = useMemo(() => pageOptions(data?.results ?? [], isClean ? pathCleaner(rules ?? []) : (path) => path), [data, rules, isClean])
  const typed = text.trim()
  const isKnown = options.some(({ value }) => value === typed)
  return (
    <span className="flex min-w-64 flex-1 items-center gap-1">
      <span className="min-w-0 flex-1">
        <Combobox
          aria-label="Page"
          placeholder="Click or type to see top pages, or paste a URL"
          searchPlaceholder="Search pages, or paste a URL"
          options={typed === '' || isKnown ? options : [...options, { value: typed, label: typed, description: 'Use this address' }]}
          value={url ?? null}
          onSearch={setText}
          loading={run.isRunning}
          empty="No page views in this time. Paste a URL to look at it anyway."
          onChange={(next) => {
            setText('')
            change({ url: next })
          }}
        />
      </span>
      {url && <IconButton label="Choose no page" icon={<X size={14} aria-hidden />} onClick={() => change({ url: undefined })} />}
    </span>
  )
}

const combined = (search: WebSearch) =>
  trends('page report', [views('dau', 'Visitors'), views('total', 'Page views'), views('unique_session', 'Sessions')], search)

function TrendTile({ search }: { search: WebSearch }) {
  const { team } = useCurrentProject()
  const [table, setTable] = useState<TileTable | null>(null)
  const query = combined(search)
  const run = useQueryRun<TrendResult[]>(team.id, { query })
  const { data } = run
  const result = useMemo(() => (data ? seriesTable(data.results) : null), [data])
  useTold(result, setTable)
  useExported('Trends over time', table)
  return (
    <WebTile
      title="Trends over time"
      about="Visitors, page views and sessions of this page."
      buttons={
        <>
          <CopyTable title="Trends over time" table={table} />
          <InsightLink href={newInsightLink(team.id, query, { name: 'Trends over time' })} />
        </>
      }
    >
      <div className="flex justify-end px-4 pt-3">
        <IntervalPicker />
      </div>
      <QueryView run={run} minHeight="23rem">
        {({ results, last_refresh }) => (
          <div className="px-4 pt-2 pb-4">
            <TimeSeriesChart title="Trends over time" results={results} interval={chartInterval(search)} timezone={team.timezone} computedAt={last_refresh} height={300} />
          </div>
        )}
      </QueryView>
    </WebTile>
  )
}

const nameOf = ({ breakdown_value: value, label }: TrendResult) => (value === BREAKDOWN_OTHER ? 'Other' : eventLabel(typeof value === 'string' ? value : label))

function EventsContent({ search, onTable }: { search: WebSearch; onTable: (table: TileTable | null) => void }) {
  const teamId = useTeamId()
  const run = useQueryRun<TrendResult[]>(teamId, { query: topEvents(search) })
  const { data } = run
  const table = useMemo(
    () => (data ? { columns: ['Event', 'Count'], rows: data.results.map((result) => [nameOf(result), result.aggregated_value ?? result.count]) } : null),
    [data],
  )
  useTold(table, onTable)
  return (
    <QueryView run={run}>
      {({ results }) =>
        results.length === 0 ? (
          <EmptyState title="No other events on this page" />
        ) : (
          <div className="p-4">
            <BarChart title="Top events" results={results.map((result) => ({ ...result, label: nameOf(result) }))} />
          </div>
        )
      }
    </QueryView>
  )
}

function EventsTile({ search }: { search: WebSearch }) {
  const teamId = useTeamId()
  const [table, setTable] = useState<TileTable | null>(null)
  useExported('Top events', table)
  return (
    <WebTile
      title="Top events"
      about="What people do most on this page. Page views and leaves are left out."
      buttons={
        <>
          <CopyTable title="Top events" table={table} />
          <InsightLink href={newInsightLink(teamId, topEvents(search), { name: 'Top events' })} />
        </>
      }
    >
      <WhenSeen>
        <EventsContent search={search} onTable={setTable} />
      </WhenSeen>
    </WebTile>
  )
}

function NoPage() {
  return (
    <div className="mt-2 flex w-full flex-col items-center justify-center gap-6 rounded-md border-2 border-dashed border-line p-4 md:flex-row md:gap-8 md:p-8">
      <FileSearch size={96} strokeWidth={1} aria-hidden className="shrink-0 text-muted" />
      <div className="max-w-140 text-center md:text-left">
        <h2 className="mb-1 text-lg font-semibold">Select a page to analyze</h2>
        <p className="text-muted">Shows who comes to any page of your site, from where, and what they do there. Use the box above to find a page, or paste its address.</p>
      </div>
    </div>
  )
}

export function PageReportPage() {
  const { search } = useWebState()
  const { url } = search
  const isPage = url !== undefined && readAddress(url).path !== ''
  const report = isPage ? reportSearch(search, url) : null
  return (
    <>
      <WebFilterBar parts={['compare']}>
        <PagePicker />
      </WebFilterBar>
      {report ? (
        <div key={url} className="mt-2 flex flex-col gap-4">
          <TrendTile search={report} />
          {ROWS.map(({ title, tiles }) => (
            <section key={title} aria-label={title} className="grid grid-cols-1 gap-4 md:grid-cols-3">
              {tiles.map((breakdown) => (
                <SingleTile key={breakdown.id} breakdown={breakdown} search={report} isFixed />
              ))}
            </section>
          ))}
          <EventsTile search={report} />
        </div>
      ) : (
        <NoPage />
      )}
    </>
  )
}
