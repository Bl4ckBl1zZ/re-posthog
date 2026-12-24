import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { CirclePlay, MonitorPlay, Settings } from 'lucide-react'
import { useEffect } from 'react'

import { useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { useListMemory } from '@/lib/list-memory'
import { plural } from '@/lib/format'

import { liveQuery } from './api'
import { type Filters, plain, readFilters } from './filters'
import type { ReplaySearch } from './routes'
import { useSavedFilters } from './saved-filters'
import { MEMORY, ReplayTabs } from './tabs'
import { Watch } from './watch'

const route = getRouteApi('/signed-in/project/$teamId/replay')

const KEPT = [...(Object.keys(readFilters({})) as (keyof Filters)[]), 'savedFilterId'] as (keyof ReplaySearch)[]

/** The recordings and the player on one page. */
export function ListPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { sessionRecordingId, savedFilterId, t, at, ...filters } = search
  const live = useQuery(liveQuery(teamId))
  useListMemory<ReplaySearch>({
    key: MEMORY,
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: KEPT,
  })

  // A link to a saved filter only has its id.
  const saved = useSavedFilters().data?.find(({ playlist }) => playlist.short_id === savedFilterId)
  const isOnlyId = saved !== undefined && Object.keys(plain(filters)).length === 0
  useEffect(() => {
    if (isOnlyId) void navigate({ search: (before) => ({ ...before, ...saved.search }), replace: true })
  }, [isOnlyId, saved, navigate])

  return (
    <>
      <SceneHeader
        name="Session replay"
        icon={<CirclePlay size={18} />}
        actions={
          <>
            {(live.data?.count ?? 0) > 0 && (
              <span role="status" title="Sessions that are being recorded now" className="flex items-center gap-1.5 px-2 text-xs text-muted">
                <span aria-hidden className="size-2 animate-pulse rounded-full bg-success" />
                {plural(live.data?.count ?? 0, 'live recording')}
              </span>
            )}
            <LinkButton size="sm" icon={<Settings size={14} aria-hidden />} to="/project/$teamId/replay/settings" params={{ teamId }}>
              Settings
            </LinkButton>
          </>
        }
      />
      <ScenePanel>
        <ScenePanelSection>
          <ScenePanelAction icon={<MonitorPlay size={14} aria-hidden />} label="Kiosk mode" href={`/project/${teamId}/replay/kiosk`} />
        </ScenePanelSection>
      </ScenePanel>
      <Watch
        header={<ReplayTabs current="all" />}
        filters={filters}
        savedId={savedFilterId}
        onFilters={(next, id) => void navigate({ search: { ...next, savedFilterId: id, sessionRecordingId }, replace: true })}
        selected={sessionRecordingId}
        onSelect={(id) => void navigate({ search: { ...filters, savedFilterId, sessionRecordingId: id }, replace: true })}
        t={t}
        at={at}
      />
    </>
  )
}
