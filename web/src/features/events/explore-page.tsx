import { getRouteApi } from '@tanstack/react-router'
import { ListTree } from 'lucide-react'
import { useMemo } from 'react'

import { useCurrentProject } from '@/app/session'
import { SceneHeader } from '@/components/scene'
import { LoadingState } from '@/components/states'
import { useListMemory } from '@/lib/list-memory'

import { EventDetails } from './event-details'
import { EVENT_KEYS, type EventSearch } from './event-search'
import { EventsTable } from './events-table'
import { DEFAULT_COLUMNS, DEFAULT_RANGE, parseKey } from './explore'
import { ActivityTabs } from './link-tabs'
import { useProjectColumns } from './project-columns'
import type { ReadyView } from './view-picker'

const route = getRouteApi('/signed-in/project/$teamId/activity/explore')

export function ExplorePage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { isLoading, own, columns, forAll } = useProjectColumns()
  useListMemory({
    key: 'events',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: [...EVENT_KEYS],
  })
  const change = (next: Partial<typeof search>, replace = false) => void navigate({ search: (before) => ({ ...before, ...next }), replace })
  const open = useMemo(() => parseKey(search.open), [search.open])
  const ready = useMemo((): ReadyView[] => {
    const plain = { filters: {}, order_by: null }
    return [
      ...(own ? [{ name: 'Project default view', state: { ...plain, columns: own } }] : []),
      { name: 'Standard view', state: { ...plain, columns: DEFAULT_COLUMNS } },
      { name: 'Event counts view', state: { ...plain, columns: ['event', 'count()'], order_by: ['count() DESC'] } },
    ]
  }, [own])
  return (
    <>
      <ActivityTabs teamId={team.id} />
      <SceneHeader name="Activity" icon={<ListTree size={20} aria-hidden />} description="Explore your events or see real-time events from your app or website." />
      {isLoading && search.columns === undefined ? (
        <LoadingState label="Loading columns…" />
      ) : (
        <EventsTable
          label="Events"
          context="events"
          search={search}
          onChange={(next: Partial<EventSearch>) => change(next)}
          defaults={{ columns, date_from: DEFAULT_RANGE.date_from ?? '-1h' }}
          ready={ready}
          forAll={forAll}
          selectedKey={open?.uuid ?? null}
        />
      )}
      <EventDetails
        teamId={team.id}
        timezone={team.timezone}
        eventKey={open}
        onClose={() => change({ open: undefined }, true)}
        onFilter={(filter) => change({ filters: [...(search.filters ?? []), filter] })}
      />
    </>
  )
}
