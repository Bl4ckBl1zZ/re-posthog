import { Dialog as Base } from '@base-ui/react/dialog'
import { Link } from '@tanstack/react-router'
import { ChevronDown, ChevronRight, CirclePlay, Copy, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type QueryNode, type QuerySpec, useQueryRun } from '@/api/query'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { QueryView } from '@/components/query-view'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { toast } from '@/components/toast'
import { SaveAsCohort } from '@/features/cohorts/save-as-cohort'
import { personsExportUrl } from '@/features/persons/api'
import { PersonName } from '@/features/persons/person-card'
import { PropertiesTable } from '@/features/persons/properties-table'
import { type PlayedRecording, RecordingDialog } from '@/features/replay/recording-dialog'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { download } from '@/lib/download'
import { formatNumber, plural } from '@/lib/format'
import { plainText } from '@/lib/plain-text'
import { useSettled } from '@/lib/use-settled'

import type { ActorChoice, Actors } from './actors'
import { type Actor, type ActorRow, actorTitle, kindOfActor, type MatchedRecording, saveActors } from './people-api'
import { eventsBehind, peopleInsight } from './people-links'
import type { InsightQuery } from './query'
import { RetentionGrid } from './retention-grid'

const PAGE = 100

interface PersonsPanelProps {
  teamId: number
  actors: Actors | null
  onClose: () => void
  /** Filters of the dashboard that the value was counted with. */
  overrides?: Omit<QuerySpec, 'query'> | undefined
}

/** The persons behind a value of a chart, in a window over the page. */
export function PersonsPanel({ teamId, actors, onClose, overrides }: PersonsPanelProps) {
  // Keeps its content while it fades away.
  const [last, setLast] = useState(actors)
  if (actors && actors !== last) setLast(actors)
  const isGrid = last?.periods !== undefined
  return (
    <Base.Root open={actors !== null} onOpenChange={(open) => !open && onClose()}>
      <Base.Portal>
        <Base.Backdrop className="fixed inset-0 z-40 bg-black/40 transition-opacity data-ending-style:opacity-0 data-starting-style:opacity-0" />
        <Base.Popup
          data-dialog
          className={cx(
            'fixed top-1/2 left-1/2 z-40 flex max-h-[calc(100dvh-2rem)] -translate-x-1/2 -translate-y-1/2 flex-col rounded-lg border border-line bg-raised shadow-popup outline-none',
            isGrid ? 'w-[min(90rem,90vw)]' : 'w-[min(37.5rem,calc(100vw-2rem))]',
          )}
        >
          {last && (
            <People key={JSON.stringify(last.source)} teamId={teamId} actors={last} overrides={overrides} />
          )}
        </Base.Popup>
      </Base.Portal>
    </Base.Root>
  )
}

interface PartProps {
  teamId: number
  actors: Actors
  overrides: PersonsPanelProps['overrides']
}

interface Choice {
  key: string
  label: string
  options: { label: string; value: unknown }[]
}

/** Two ways to write the same day or value. */
const isSame = (a: unknown, b: unknown): boolean => {
  if (typeof a === 'string' && typeof b === 'string' && /^\d{4}-\d\d-\d\d/.test(a) && /^\d{4}-\d\d-\d\d/.test(b)) {
    const clean = (text: string) => (text.length === 10 ? `${text}T00:00` : text.replace(' ', 'T').slice(0, 16))
    return clean(a) === clean(b)
  }
  return JSON.stringify(a ?? null) === JSON.stringify(b ?? null)
}

/** What the server knows about the other points of the same chart. */
interface Options {
  day?: Choice['options'] | null
  series?: Choice['options'] | null
  compare?: Choice['options'] | null
  breakdown?: Choice['options'] | null
  breakdowns?: { values: Choice['options'] }[] | null
}

function choicesOf(source: QueryNode, own: ActorChoice[], known: Options | undefined): Choice[] {
  const isFunnel = source.kind === 'FunnelsActorsQuery'
  const all: Choice[] = []
  const add = (key: string, label: string, options: Choice['options'] | null | undefined) => {
    if (options && options.length > 1) all.push({ key, label, options })
  }
  add('series', 'Series', known?.series)
  if (!own.some(({ key }) => key === 'day') && source.day !== undefined) add('day', 'Day', known?.day)
  for (const { key, label, options } of own) add(key, label, options)
  add('compare', 'Period', known?.compare)
  add(isFunnel ? 'funnelStepBreakdown' : 'breakdown', 'Breakdown value', known?.breakdown)
  known?.breakdowns?.forEach(({ values }, index) => add(`breakdown.${index}`, `Breakdown value ${index + 1}`, values))
  return all
}

const valueAt = (source: QueryNode, key: string): unknown => {
  const [name = '', place] = key.split('.')
  const value = source[name]
  return place === undefined ? value : Array.isArray(value) ? (value as unknown[])[Number(place)] : undefined
}

function withValue(source: QueryNode, key: string, value: unknown): QueryNode {
  const [name = '', place] = key.split('.')
  if (place === undefined) return { ...source, [name]: value }
  const list = Array.isArray(source[name]) ? [...(source[name] as unknown[])] : []
  list[Number(place)] = value
  return { ...source, [name]: list }
}

function People({ teamId, actors, overrides }: PartProps) {
  const [source, setSource] = useState(actors.source)
  const [search, setSearch] = useState('')
  const settled = useSettled(search.trim())
  const [limit, setLimit] = useState(PAGE)
  const inner = source.source as InsightQuery | undefined
  const knowsOthers = inner?.kind === 'TrendsQuery' || inner?.kind === 'FunnelsQuery'
  // About the whole chart, so it stays the same when somebody goes to another point.
  const others = useQueryRun(teamId, knowsOthers ? { ...overrides, query: { kind: 'InsightActorsQueryOptions', source: actors.source } } : null)
  const choices = choicesOf(source, actors.choices ?? [], others.data as Options | undefined)
  const isGrid = actors.periods !== undefined
  const query: QueryNode = isGrid
    ? { kind: 'ActorsQuery', source, select: ['actor', 'appearances'], orderBy: ['length(appearances) DESC'], ...(settled && { search: settled }) }
    : { kind: 'ActorsQuery', source: { ...source, includeRecordings: true }, select: ['actor', 'event_count', 'matched_recordings'], orderBy: ['event_count DESC'], ...(settled && { search: settled }) }
  const run = useQueryRun<ActorRow[]>(teamId, { ...overrides, query: { ...query, limit } })
  const rows = run.data?.results ?? []
  const kind = kindOfActor(rows[0]?.[0])
  const missing = Number((run.data as { missing_actors_count?: number } | undefined)?.missing_actors_count ?? 0)
  const isFirst = JSON.stringify(source) === JSON.stringify(actors.source)
  const title = isFirst
    ? actors.title
    : choices
        .map(({ key, options }) => options.find(({ value }) => isSame(value, valueAt(source, key)))?.label)
        .filter(Boolean)
        .join(' · ') || actors.title
  const save = useMutation({
    mutationFn: () => saveActors(teamId, overrides ?? {}, { ...query, source }, title),
    onError: (error) => toast.error('The file could not be made', error.message),
  })
  const exportCsv = () => {
    if (kind === 'person' && settled === '') download(personsExportUrl(teamId, { source, overrides: overrides?.filtersOverride }))
    else save.mutate()
  }
  const events = overrides === undefined ? eventsBehind(source) : null
  const [playing, setPlaying] = useState<{ list: PlayedRecording[]; at: number } | null>(null)
  const recordings = isGrid ? [] : rows.flatMap((row) => (row[2] ?? []).map(toPlayed))
  const count = rows.length + (run.data?.hasMore ? 0 : missing)
  return (
    <>
      <header className="flex items-start gap-4 px-5 pt-4 pb-2">
        <Base.Title className="min-w-0 flex-1 text-lg font-semibold wrap-anywhere">{title}</Base.Title>
        <Base.Close render={<IconButton label="Close" icon={<X size={16} aria-hidden />} />} />
      </header>
      <div className="flex flex-col gap-2 px-5 pb-2">
        {missing > 0 && kind === 'person' && (
          <Banner>
            {plural(missing, 'person')} {missing === 1 ? 'is' : 'are'} not shown, because they were merged with those in the list, or deleted.
          </Banner>
        )}
        <Input
          type="search"
          aria-label="Search the list"
          placeholder={kind === 'group' ? 'Search by group name or key' : kind === 'session' ? 'Search by session ID' : 'Search by name, email or distinct ID'}
          value={search}
          onValueChange={setSearch}
        />
        {choices.map(({ key, label, options }) => {
          const now = valueAt(source, key) ?? (key === 'series' ? 0 : undefined)
          const at = options.findIndex(({ value }) => isSame(value, now))
          return (
            <Select
              key={key}
              aria-label={label}
              // A value that the server does not list still says that something is chosen.
              options={[...options.map((option, index) => ({ value: String(index), label: option.label })), ...(at < 0 ? [{ value: '-1', label: now === undefined ? `Any ${label.toLowerCase()}` : plainText(now) }] : [])]}
              value={String(at)}
              onChange={(next) => {
                const chosen = options[Number(next)]
                if (!chosen) return
                setLimit(PAGE)
                setSource(withValue(source, key, chosen.value))
              }}
            />
          )
        })}
        <div className="flex min-h-7 items-center justify-between gap-2 text-muted">
          <span role="status">
            {run.data && (
              <>
                {run.data.hasMore && 'More than '}
                <strong className="font-semibold text-text">
                  {count === 0 ? 'No' : formatNumber(count)} unique {count === 1 ? kind : `${kind}s`}
                </strong>
              </>
            )}
          </span>
          {!isGrid && (
            <Button
              size="sm"
              icon={<CirclePlay size={14} aria-hidden />}
              disabledReason={recordings.length === 0 ? 'None of them has a recording of this.' : undefined}
              onClick={() => setPlaying({ list: recordings, at: 0 })}
            >
              View recordings
            </Button>
          )}
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-auto bg-sunken/50 px-5 py-2" tabIndex={0} role="region" aria-label={`List of ${kind}s`}>
        <QueryView run={run} quiet minHeight="8rem">
          {({ results, hasMore }) => (
            <>
              {results.length === 0 ? (
                <EmptyState title={settled ? 'Nobody fits the search' : 'Nobody'}>{settled ? 'Try other words.' : 'Nobody stands behind this value.'}</EmptyState>
              ) : isGrid ? (
                <RetentionGrid rows={results} periods={actors.periods!} picked={actors.period} />
              ) : (
                <ul className="flex flex-col gap-2">
                  {results.map((row) => (
                    <Person key={row[0].id} row={row} teamId={teamId} onPlay={(list, at) => setPlaying({ list, at })} />
                  ))}
                </ul>
              )}
              {hasMore && (
                <div className="flex justify-center p-4">
                  <Button variant="primary" onClick={() => setLimit(limit + PAGE)} loading={run.isRunning}>
                    Load more {kind}s
                  </Button>
                </div>
              )}
            </>
          )}
        </QueryView>
      </div>
      <footer className="flex flex-wrap justify-between gap-2 border-t border-line px-5 py-3">
        <div className="flex flex-wrap gap-2">
          {rows.length > 0 && (
            <Button size="sm" loading={save.isPending} onClick={exportCsv}>
              Download CSV
            </Button>
          )}
          {rows.length > 0 && kind === 'person' && <SaveAsCohort teamId={teamId} name={title} filters={overrides?.filtersOverride} query={{ ...query, source, select: ['actor'] }} />}
        </div>
        {/* A dashboard can change the numbers, and neither page would know. */}
        {overrides === undefined && (
          <div className="flex flex-wrap gap-2">
            {events && (
              <LinkButton size="sm" to="/project/$teamId/activity/explore" params={{ teamId }} search={events} target="_blank">
                View events
              </LinkButton>
            )}
            <LinkButton size="sm" variant="primary" to="/project/$teamId/insights/new" params={{ teamId }} search={{ q: peopleInsight(source) }}>
              Open as new insight
            </LinkButton>
          </div>
        )}
      </footer>
      <RecordingDialog
        recording={playing ? (playing.list[playing.at] ?? null) : null}
        onClose={() => setPlaying(null)}
        title={playing && playing.list.length > 1 ? `Recording ${playing.at + 1} of ${playing.list.length}` : undefined}
        onNext={playing && playing.at + 1 < playing.list.length ? () => setPlaying({ ...playing, at: playing.at + 1 }) : undefined}
      />
    </>
  )
}

/** Starts a moment before the event, as somebody wants to see how it came to it. */
const toPlayed = ({ session_id, events }: MatchedRecording): PlayedRecording => ({ sessionId: session_id, at: events[0]?.timestamp })

function Person({ row: [actor, count, recordings], teamId, onPlay }: { row: ActorRow; teamId: number; onPlay: (list: PlayedRecording[], at: number) => void }) {
  const [open, setOpen] = useState(false)
  const [tab, setTab] = useState<'properties' | 'recordings'>('properties')
  const kind = kindOfActor(actor)
  const list = (recordings ?? []).map(toPlayed)
  const name = actorTitle(actor)
  const about = kind === 'session' ? (actor.person?.properties ?? {}) : (actor.properties ?? {})
  return (
    <li className="rounded-md border border-line bg-surface">
      <div className="flex items-center gap-2 p-2">
        <IconButton
          size="sm"
          label={open ? `Show less about ${name}` : `Show more about ${name}`}
          aria-expanded={open}
          icon={open ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
          onClick={() => setOpen(!open)}
        />
        <div className="flex min-w-0 flex-1 flex-col items-start">
          <ActorName actor={actor} teamId={teamId} />
          {kind === 'person' && actor.distinct_ids?.[0] !== undefined && <CopyId id={actor.distinct_ids[0]} />}
        </div>
        {typeof count === 'number' && (
          <span title={`${name} has ${count} at this point.`}>
            <Badge>{formatNumber(count)}</Badge>
          </span>
        )}
        {kind !== 'group' && (
          <Button
            size="sm"
            icon={<CirclePlay size={14} aria-hidden />}
            disabledReason={list.length === 0 ? 'There is no recording of this.' : undefined}
            onClick={() => {
              if (list.length === 1) return onPlay(list, 0)
              setTab('recordings')
              setOpen(true)
            }}
          >
            {list.length > 1 ? `${list.length} recordings` : 'View recording'}
          </Button>
        )}
      </div>
      {open && (
        <div className="border-t border-line px-3 pb-3">
          <Tabs
            label={`About ${name}`}
            value={tab}
            onChange={setTab}
            tabs={[
              {
                value: 'properties',
                label: kind === 'session' ? 'Person' : 'Properties',
                content: Object.keys(about).length > 0 ? <PropertiesTable embedded label={`Properties of ${name}`} kind={kind === 'group' ? 'group' : 'person'} properties={about} /> : <p className="text-muted">No properties are known.</p>,
              },
              ...(kind === 'group'
                ? []
                : [
                    {
                      value: 'recordings' as const,
                      label: 'Recordings',
                      content: (
                        <div className="flex flex-col items-start gap-2">
                          <p>{plural(list.length, 'matched recording')}</p>
                          {list.map((one, index) => (
                            <Button key={one.sessionId} size="sm" icon={<CirclePlay size={14} aria-hidden />} onClick={() => onPlay(list, index)}>
                              View recording {index + 1}
                            </Button>
                          ))}
                        </div>
                      ),
                    },
                  ]),
            ]}
          />
        </div>
      )}
    </li>
  )
}

/** The name with the way to the person, group or session. */
export function ActorName({ actor, teamId }: { actor: Actor; teamId: number }): ReactNode {
  const kind = kindOfActor(actor)
  if (kind === 'group') {
    const key = actor.group_key ?? actor.id
    return (
      <Link to="/project/$teamId/groups/$index/$groupKey" params={{ teamId, index: actor.group_type_index ?? 0, groupKey: key }} className="font-medium wrap-anywhere text-accent hover:underline">
        {actorTitle(actor)}
      </Link>
    )
  }
  if (kind === 'session') return <span className="font-mono text-xs wrap-anywhere">{actor.session_id}</span>
  if (!actor.properties) return <span className="wrap-anywhere">{actor.distinct_ids?.[0] ?? actor.id}</span>
  return <PersonName person={{ id: actor.id, distinctId: actor.distinct_ids?.[0] ?? '', properties: actor.properties }} />
}

function CopyId({ id }: { id: string }) {
  const shown = id.length > 32 ? `${id.slice(0, 15)}…${id.slice(-15)}` : id
  return (
    <button
      type="button"
      aria-label={`Copy the distinct ID ${id}`}
      title={id}
      onClick={() =>
        void copyText(id).then(
          () => toast.success('Distinct ID copied'),
          (error: Error) => toast.error('Could not copy', error.message),
        )
      }
      className="inline-flex max-w-full items-center gap-1 rounded-sm font-mono text-xs text-muted hover:text-text"
    >
      <span className="truncate">{shown}</span>
      <Copy size={11} aria-hidden className="shrink-0" />
    </button>
  )
}
