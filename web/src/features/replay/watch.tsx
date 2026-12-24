import { keepPreviousData, useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { CirclePlay } from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { EmptyState } from '@/components/states'

import { listRecordings, personQuery, recordingQuery } from './api'
import type { Change } from './chips'
import type { Fact } from './device'
import { FilterBar } from './filter-bar'
import { FilterPanel, type PanelTab } from './filter-panel'
import { addFilters, type Filters, lengthOf, plain } from './filters'
import { usePreferences } from './preferences'
import { nextOf } from './queue'
import { nameOf } from './recording-row'
import { RecordingsBox, type RecordingsBoxProps } from './recordings-box'
import { RecordingView } from './recording-view'
import { SaveDialog, useSavedFilters, useSaveFilter } from './saved-filters'
import { toggleList, WatchLayout } from './watch-layout'

interface WatchProps {
  filters: Filters
  /** Gets the id of the saved filter that they are from, if there is one. */
  onFilters: (filters: Filters, savedId?: string) => void
  savedId?: string | undefined
  /** The open recording. The first of the list without it. */
  selected: string | undefined
  onSelect: (id: string | undefined) => void
  /** Where the open one starts. */
  at?: string | undefined
  t?: number | undefined
  /** On a page about something else, such as a person. */
  embedded?: boolean
  /** What these filters are reset to there. */
  base?: Filters
  /** Above the filters. */
  header?: ReactNode
  picks?: RecordingsBoxProps['picks']
}

/** Goes back further, if there was nothing. */
const STEPS: [from: string, label: string][] = [
  ['-3d', 'last 3 days'],
  ['-7d', 'last 7 days'],
  ['-14d', 'last 14 days'],
  ['-30d', 'last 30 days'],
  ['all', 'all time'],
]

/** The list of recordings with its filters at the left, and the player at the right. */
export function Watch({ filters, onFilters, savedId, selected, onSelect, at, t, embedded = false, base = {}, header, picks }: WatchProps) {
  const { team } = useCurrentProject()
  const { hideViewed, autoplay, isListOpen } = usePreferences()
  const [panel, setPanel] = useState<PanelTab | null>(null)
  const [isSaving, setIsSaving] = useState(false)
  const [first, setFirst] = useState<string | undefined>()
  const saved = useSavedFilters().data?.find(({ playlist }) => playlist.short_id === savedId)
  const { update } = useSaveFilter()

  // Whoever asks for one person wants to see that one, a colleague as well.
  const usualTests = team.test_account_filters_default_checked && !filters.person && !filters.distinct_id
  const hidesTests = filters.withoutTests ?? usualTests
  const asked = useMemo(() => plain({ ...filters, ...lengthOf(filters), withoutTests: hidesTests }), [filters, hidesTests])
  const list = useInfiniteQuery({
    queryKey: ['recordings', team.id, 'list', asked, team.timezone, hideViewed],
    queryFn: ({ pageParam, signal }) => listRecordings(team.id, { filters: asked, hideViewed }, team.timezone, pageParam, signal),
    initialPageParam: null as string | null,
    getNextPageParam: ({ next }) => next,
    placeholderData: keepPreviousData,
    // What was just watched can be hidden, and would go from under whoever watches it.
    refetchOnWindowFocus: false,
  })
  const rows = useMemo(() => {
    const all = list.data?.pages.flatMap(({ results }) => results)
    // In the order in which they are shown, so that the next one is the one below.
    return all && [...all.filter(({ ongoing }) => ongoing), ...all.filter(({ ongoing }) => !ongoing)]
  }, [list.data])

  // It stays, also if a newer one comes to the top of the list.
  const isFirstGone = first === undefined || !rows?.some(({ id }) => id === first)
  const top = rows?.[0]?.id
  useEffect(() => {
    if (isFirstGone && !list.isPlaceholderData) setFirst(top)
  }, [isFirstGone, list.isPlaceholderData, top])
  const current = selected ?? first
  const next = nextOf(rows ?? [], current, autoplay ?? 'older')
  const place = rows?.findIndex(({ id }) => id === current) ?? -1
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = list
  const isNearEnd = rows !== undefined && place >= 0 && place >= rows.length - 2
  useEffect(() => {
    // So that there is a next one.
    if (isNearEnd && hasNextPage && !isFetchingNextPage && !isFetchNextPageError) void fetchNextPage()
  }, [isNearEnd, hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage])

  const person = useQuery({ ...personQuery(team.id, filters.person ?? ''), enabled: filters.person !== undefined })
  const openOne = useQuery({ ...recordingQuery(team.id, selected ?? ''), enabled: selected !== undefined })
  const change: Change = (some) => onFilters({ ...filters, ...some }, savedId)
  const replace = (all: Filters, id?: string) => onFilters(embedded && id === undefined ? { ...base, ...plain(all) } : all, id)
  const byFact = (fact: Fact, value: string) => change(addFilters(filters, { properties: [{ type: 'event', key: fact, operator: 'exact', value: [value] }] }))
  const step = STEPS[STEPS.findIndex(([from]) => from === (filters.from ?? '-3d')) + 1]
  const isElsewhere = selected !== undefined && rows !== undefined && place < 0 && !list.isPlaceholderData && openOne.data !== undefined && !openOne.data.viewed
  const further = (
    <span className="flex flex-col items-center gap-2">
      Looking for older recordings?
      <span className="flex flex-wrap justify-center gap-2">
        {step && filters.to === undefined && (
          <Button size="sm" onClick={() => change({ from: step[0] })}>
            Search {step[1]}
          </Button>
        )}
        <Button size="sm" variant="ghost" onClick={() => setPanel('filters')}>
          Show filters
        </Button>
      </span>
    </span>
  )

  const box = (
    <div className="flex h-full min-h-0 flex-col gap-2">
      {header}
      <FilterBar
        filters={filters}
        hidesTests={hidesTests}
        usualTests={usualTests}
        onChange={change}
        onReplace={replace}
        saved={saved}
        personName={person.data?.name}
        panel={panel}
        onPanel={setPanel}
        onSave={() => setIsSaving(true)}
        onUpdate={() => saved && update.mutate({ id: saved.playlist.short_id, filters: { ...filters, withoutTests: hidesTests } })}
        isLoading={list.isRefetching && !isFetchingNextPage}
        onReload={() => void list.refetch()}
      />
      <div className="min-h-0 flex-1">
        <RecordingsBox
          label="Recordings"
          rows={rows}
          error={isFetchNextPageError ? null : list.error}
          onRetry={() => void list.refetch()}
          current={current}
          onOpen={(id) => {
            setPanel(null)
            onSelect(id)
          }}
          nextId={autoplay === null ? undefined : next?.id}
          canHide
          sorting={{
            order: filters.order ?? 'start_time',
            direction: filters.direction ?? 'desc',
            onChange: change,
          }}
          more={{ hasMore: hasNextPage, isLoading: isFetchingNextPage, error: isFetchNextPageError ? list.error : null, load: () => void fetchNextPage() }}
          end={further}
          empty={
            <EmptyState
              icon={<CirclePlay size={20} aria-hidden />}
              title="No recording fits"
              action={
                <span className="flex flex-col items-center gap-2 text-xs">
                  {further}
                  {!embedded && (
                    <LinkButton size="sm" variant="ghost" to="/project/$teamId/replay/settings" params={{ teamId: team.id }}>
                      Recording settings
                    </LinkButton>
                  )}
                </span>
              }
            >
              {hideViewed ? 'Recordings that were watched are hidden.' : 'Sessions appear here a few seconds after they start.'}
            </EmptyState>
          }
          onFact={byFact}
          onCollapse={() => toggleList(true)}
          picks={picks}
        />
      </div>
      <SaveDialog open={isSaving} onClose={() => setIsSaving(false)} filters={{ ...filters, withoutTests: hidesTests }} onSaved={({ short_id }) => onFilters({ ...filters, withoutTests: hidesTests }, short_id)} />
    </div>
  )
  return (
    <WatchLayout embedded={embedded} list={box}>
      {panel !== null ? (
        <FilterPanel
          tab={panel}
          onTab={setPanel}
          filters={filters}
          hidesTests={hidesTests}
          onChange={change}
          onReplace={replace}
          saved={saved}
          personName={person.data?.name}
          onClose={() => setPanel(null)}
        />
      ) : current === undefined ? (
        <EmptyState icon={<CirclePlay size={20} aria-hidden />} title={rows === undefined ? 'Loading recordings…' : 'No recording selected'}>
          {rows !== undefined && 'Change the filters or the dates to find some.'}
        </EmptyState>
      ) : (
        <div className="flex h-full min-h-0 flex-col">
          {isElsewhere && (
            <div className="p-2">
              <Banner tone="warning">
                <span className="flex flex-wrap items-center gap-2">
                  This recording does not fit the filters.
                  {top !== undefined && (
                    <Button size="sm" onClick={() => onSelect(undefined)}>
                      Open the first that does
                    </Button>
                  )}
                </span>
              </Banner>
            </div>
          )}
          <div className="min-h-0 flex-1">
            <RecordingView
              key={current}
              recordingId={current}
              at={selected === undefined ? undefined : at}
              t={selected === undefined ? undefined : t}
              onNext={next && (() => onSelect(next.id))}
              nextLabel={next && nameOf(next)}
              onToggleList={() => toggleList(isListOpen)}
              onFilter={(some) => change(addFilters(filters, some))}
              onDeleted={() => onSelect(next?.id)}
            />
          </div>
        </div>
      )}
    </WatchLayout>
  )
}
