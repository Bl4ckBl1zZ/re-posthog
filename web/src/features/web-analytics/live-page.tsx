import { ArrowLeft, ArrowRight, GripVertical, Info, LayoutGrid, RefreshCw } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject, useTeamId } from '@/app/session'
import { PlacesCredit, slotColor, TimeSeriesChart, type TrendResult } from '@/charts'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { FilterBar } from '@/components/filter-bar'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { Tooltip } from '@/components/tooltip'
import type { LiveEvent } from '@/features/events/api'
import { PersonName } from '@/features/persons/person-card'
import { RecordingButton } from '@/features/replay/recording-dialog'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'
import { eventLabel } from '@/lib/labels'
import { useStored } from '@/lib/stored'

import { conditionsOf, useOnline } from './api'
import { showValue } from './breakdowns'
import { DomainPicker } from './domains'
import { CleanPaths, FiltersButton } from './filter-bar'
import { type Counted, type LiveSummary, withOther } from './live-window'
import { useLiveViews } from './use-live-views'
import { useWebState } from './use-search'
import { ValueName } from './value-name'

const CARDS = ['minutes', 'pages', 'referrers', 'devices', 'browsers', 'countries', 'events'] as const
type CardId = (typeof CARDS)[number]
const TITLES: Record<CardId, string> = {
  minutes: 'Active users per minute',
  pages: 'Top pages (last 30 minutes)',
  referrers: 'Top referrers (last 30 minutes)',
  devices: 'Devices',
  browsers: 'Browsers',
  countries: 'Countries',
  events: 'Live events',
}

const USUAL: CardId[] = [...CARDS]
/** A card that is new since then goes to the end. */
export function readOrder(value: unknown): CardId[] | undefined {
  if (!Array.isArray(value)) return undefined
  const known = CARDS.filter((card) => value.includes(card)).sort((a, b) => value.indexOf(a) - value.indexOf(b))
  return [...known, ...CARDS.filter((card) => !known.includes(card))]
}

export function moveCard(order: readonly CardId[], card: CardId, to: CardId): CardId[] {
  const rest = order.filter((one) => one !== card)
  const isForward = order.indexOf(card) < order.indexOf(to)
  return rest.toSpliced(rest.indexOf(to) + (isForward ? 1 : 0), 0, card)
}

function Bar({ isEditing, onEdit, onReset, refresh, isRunning }: { isEditing: boolean; onEdit: (isEditing: boolean) => void; onReset: () => void; refresh: () => void; isRunning: boolean }) {
  const { search, change } = useWebState()
  const filters = search.filters ?? []
  return (
    <div className="z-10 -mx-1 mb-4 flex flex-wrap items-start justify-between gap-2 bg-page px-1 py-2 md:sticky md:top-12">
      <div className="min-w-0 grow">
        <FilterBar
          groups={['event_properties', 'session_properties', 'person_properties', 'cohorts']}
          filters={filters}
          eventNames={['$pageview']}
          onChange={(next) => change({ filters: next.length > 0 ? next : undefined })}
        >
          {(filters.length > 0 || search.device) && (
            <Button variant="ghost" onClick={() => change({ filters: undefined, device: undefined })}>
              Clear all
            </Button>
          )}
        </FilterBar>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <IconButton label="Refresh" variant="secondary" loading={isRunning} icon={<RefreshCw size={14} aria-hidden />} onClick={refresh} />
        {isEditing ? (
          <>
            <Button onClick={onReset}>Reset layout</Button>
            <Button variant="primary" onClick={() => onEdit(false)}>
              Done
            </Button>
          </>
        ) : (
          <Button icon={<LayoutGrid size={14} aria-hidden />} onClick={() => onEdit(true)}>
            Edit layout
          </Button>
        )}
        <FiltersButton withGoal={false} />
        <CleanPaths />
        <DomainPicker />
      </div>
    </div>
  )
}

function Stat({ label, about, value }: { label: string; about: string; value: number | undefined }) {
  return (
    <div role="group" aria-label={label} className="flex flex-col">
      <span className="flex items-center gap-1 text-xs font-medium text-muted uppercase">
        {label}
        <Tooltip content={about}>
          <span tabIndex={0} className="rounded-full">
            <Info size={12} aria-hidden />
            <span className="sr-only">{about}</span>
          </span>
        </Tooltip>
      </span>
      {value === undefined ? <Skeleton className="mt-1 h-7 w-16" /> : <span className="text-2xl font-bold tabular-nums">{formatNumber(value)}</span>}
    </div>
  )
}

const CARD = 'flex h-full min-h-85 flex-col rounded-lg border border-line bg-surface p-4'

function Card({ title, note, children }: { title: string; note?: string; children: ReactNode }) {
  return (
    <section aria-label={title} className={CARD}>
      <div className="mb-4 flex items-baseline justify-between gap-2">
        <h2 className="font-semibold">{title}</h2>
        {note && <span className="text-xs text-muted">{note}</span>}
      </div>
      <div className="flex min-h-0 flex-1 flex-col">{children}</div>
    </section>
  )
}

const Nobody = ({ children }: { children: string }) => <p className="flex flex-1 items-center justify-center text-muted">{children}</p>

const instant = (time: number) => new Date(time).toISOString().replace('.000', '')

function Minutes({ minutes }: Pick<LiveSummary, 'minutes'>) {
  const { team } = useCurrentProject()
  if (minutes.every(({ fresh, back }) => fresh + back === 0)) return <Nobody>No activity in the last 30 minutes</Nobody>
  const days = minutes.map(({ time }) => instant(time))
  const series = (label: string, order: number, data: number[]): TrendResult => ({ label, order, days, data, count: data.reduce((sum, value) => sum + value, 0) })
  return (
    <TimeSeriesChart
      title={TITLES.minutes}
      display="bar"
      stacked
      results={[
        series('New visitors', 0, minutes.map(({ fresh }) => fresh)),
        series('Returning visitors', 1, minutes.map(({ back }) => back)),
      ]}
      interval="minute"
      timezone={team.timezone}
      height={260}
    />
  )
}

const percent = (share: number) => `${(share * 100).toFixed(1)}%`

function TopList({ title, name, items, kind, empty }: { title: string; name: string; items: Counted[]; kind: string; empty: string }) {
  if (items.length === 0) return <Nobody>{empty}</Nobody>
  return (
    <DataTable
      label={title}
      columns={[
        { id: 'value', header: name, cell: ({ value }) => <span className="wrap-anywhere">{showValue(kind, value)}</span> },
        {
          id: 'views',
          header: 'Views',
          align: 'right',
          cell: ({ count, share }) => (
            <span className="whitespace-nowrap">
              <span className="font-semibold">{formatNumber(count)}</span> <span className="text-xs text-muted">({percent(share)})</span>
            </span>
          ),
        },
      ]}
      rows={items.slice(0, 10)}
      rowKey={({ value }) => value ?? ''}
    />
  )
}

/** The number of people, and which part of them each value has. */
function Shares({ items, total, unit, kind, empty }: { items: Counted[]; total: number; unit: string; kind: string; empty: string }) {
  if (items.length === 0) return <Nobody>{empty}</Nobody>
  return (
    <>
      <div className="mb-4 text-center">
        <div className="text-3xl font-bold tabular-nums">{formatNumber(total)}</div>
        <div className="text-xs text-muted">{unit}</div>
      </div>
      <ul className="flex flex-col gap-2">
        {withOther(items, 7).map(({ value, count, share }, index) => {
          const label = value === 'Other' ? value : showValue(kind, value)
          return (
            <li key={value ?? ''} title={`${label}: ${formatNumber(count)}`} className={cx('flex items-center gap-2 text-xs', index === 0 ? 'font-medium' : 'text-muted')}>
              <span className="w-28 truncate">{value === 'Other' ? label : <ValueName breakdown={kind} value={value} />}</span>
              <span aria-hidden className="h-2 flex-1 overflow-hidden rounded-full bg-sunken">
                <span className="block h-full rounded-full transition-[width] duration-300" style={{ width: `${share * 100}%`, backgroundColor: slotColor(index) }} />
              </span>
              <span className="w-10 text-right tabular-nums">{Math.round(share * 100)}%</span>
            </li>
          )
        })}
      </ul>
    </>
  )
}

const addressOf = ({ properties }: LiveEvent) => [properties.$current_url, properties.$screen_name, properties.$pathname].find((one) => typeof one === 'string' && one !== '') as string | undefined

function Events({ events }: { events: LiveEvent[] }) {
  return (
    <div className="max-h-80 overflow-y-auto">
      <DataTable
        label="Live events"
        columns={[
          { id: 'event', header: 'Event', cell: ({ event }) => <span title={event}>{eventLabel(event)}</span> },
          { id: 'person', header: 'Person distinct ID', cell: ({ distinct_id }) => <PersonName person={{ distinctId: distinct_id }} /> },
          { id: 'url', header: 'URL / Screen', belowOnPhone: true, cell: (event) => <span className="wrap-anywhere">{addressOf(event) ?? '–'}</span> },
          { id: 'time', header: 'Time', belowOnPhone: true, cell: ({ timestamp }) => <TimeAgo value={timestamp} /> },
          {
            id: 'recording',
            header: 'Recording',
            hideHeader: true,
            align: 'right',
            cell: ({ properties, timestamp }) =>
              typeof properties.$session_id === 'string' && properties.$session_id !== '' ? <RecordingButton sessionId={properties.$session_id} at={timestamp} /> : null,
          },
        ]}
        rows={events}
        rowKey={({ uuid }) => uuid}
        empty={<EmptyState title="Waiting for events">Each one shows up here as it arrives.</EmptyState>}
      />
    </div>
  )
}

const LOADING = <Skeleton className="w-full flex-1" />

export function WebLivePage() {
  const teamId = useTeamId()
  const { team } = useCurrentProject()
  const { search } = useWebState()
  const everybody = useOnline(teamId)
  const { summary, events, status, error, isRunning, refresh } = useLiveViews(search)
  const [order, setOrder] = useStored(`web-live-cards:${teamId}`, readOrder, USUAL)
  const [isEditing, setEditing] = useState(false)
  const [dragged, setDragged] = useState<CardId | null>(null)
  const hasFilters = conditionsOf(search).length > 0 || search.external === true

  const content = (id: CardId): ReactNode => {
    if (id === 'events') {
      return status === null ? <Nobody>There is no list with these filters, because only the server can check them.</Nobody> : <Events events={events} />
    }
    if (!summary) return LOADING
    const { minutes, pages, referrers, devices, browsers, countries, visitors } = summary
    switch (id) {
      case 'minutes':
        return <Minutes minutes={minutes} />
      case 'pages':
        return <TopList title="Top pages" name="Path" kind="Page" items={pages} empty="No page views in the last 30 minutes" />
      case 'referrers':
        return <TopList title="Top referrers" name="Referrer" kind="InitialReferringDomain" items={referrers} empty="No referrers in the last 30 minutes" />
      case 'devices':
        return <Shares items={devices} total={visitors} unit="unique visitors" kind="DeviceType" empty="No device data" />
      case 'browsers':
        return <Shares items={browsers} total={browsers.filter(({ value }) => value !== null).length} unit="unique browsers" kind="Browser" empty="No browser data" />
      case 'countries':
        return (
          <>
            <Shares items={countries} total={visitors} unit="unique visitors" kind="Country" empty="No country data" />
            <p className="mt-auto pt-3 text-xs text-muted">
              <PlacesCredit />
            </p>
          </>
        )
    }
  }

  return (
    <>
      <Bar isEditing={isEditing} onEdit={setEditing} onReset={() => setOrder(USUAL)} refresh={refresh} isRunning={isRunning} />
      {status === null && (
        <div className="mb-4">
          <Banner tone="warning">The browser cannot check these filters on events as they arrive, so the numbers are asked for every 30 seconds instead.</Banner>
        </div>
      )}
      {error && (
        <div className="mb-4">
          <ErrorState error={error} onRetry={refresh} />
        </div>
      )}
      <div className="mb-6 flex flex-wrap items-center gap-4 md:gap-6">
        <Stat label="Users online" about="People who were active in the last 5 minutes." value={hasFilters ? summary?.online : everybody} />
        <span aria-hidden className="hidden h-10 w-px bg-line md:block" />
        <Stat label="Unique visitors" about="Different visitors in the last 30 minutes." value={summary?.visitors} />
        <span aria-hidden className="hidden h-10 w-px bg-line md:block" />
        <Stat label="Pageviews" about="Pages that were viewed in the last 30 minutes." value={summary?.views} />
      </div>
      <ul className="mb-6 grid grid-cols-1 gap-6 md:grid-cols-2">
        {order.map((id, index) => (
          <li
            key={id}
            draggable={isEditing}
            onDragStart={() => setDragged(id)}
            onDragEnd={() => setDragged(null)}
            onDragOver={(event) => dragged && event.preventDefault()}
            onDrop={(event) => {
              event.preventDefault()
              if (dragged && dragged !== id) setOrder(moveCard(order, dragged, id))
              setDragged(null)
            }}
            className={cx(
              'relative min-w-0',
              id === 'events' && 'md:col-span-2',
              isEditing && 'cursor-move rounded-lg border-2 border-dashed border-control p-1',
              dragged === id && 'opacity-60',
            )}
          >
            {isEditing && (
              <span className="absolute top-2 right-2 z-1 flex items-center rounded-md border border-line bg-raised">
                <IconButton
                  size="sm"
                  label={`Move ${TITLES[id]} back`}
                  disabled={index === 0}
                  icon={<ArrowLeft size={14} aria-hidden />}
                  onClick={() => setOrder(moveCard(order, id, order[index - 1]!))}
                />
                <GripVertical size={14} aria-hidden className="text-muted" />
                <IconButton
                  size="sm"
                  label={`Move ${TITLES[id]} on`}
                  disabled={index === order.length - 1}
                  icon={<ArrowRight size={14} aria-hidden />}
                  onClick={() => setOrder(moveCard(order, id, order[index + 1]!))}
                />
              </span>
            )}
            <Card title={TITLES[id]} {...(id === 'minutes' && { note: team.timezone })}>
              {content(id)}
            </Card>
          </li>
        ))}
      </ul>
    </>
  )
}
