import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { BellPlus } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'

import { AlertWizard } from './alert-wizard'
import { hasLogsQuery, type SavedView, viewsQuery } from './api'
import { useLogColumns } from './columns'
import { Install } from './install'
import { LogsScene } from './logs-scene'
import { LogsViewer, onlyThis } from './logs-viewer'
import { type LogsSearch, toLogsFilter } from './search'
import { summarize } from './summary'
import { useTimeZone } from './time-zone'
import { fromView, fromViewColumns, toView, toViewColumns } from './views'
import { SavedViews } from './views-menu'

const route = getRouteApi('/signed-in/project/$teamId/logs')

/** The address has only the name of a view: a link to it. */
const isLinkToView = ({ saved, lost: _, ...rest }: LogsSearch) => saved !== undefined && Object.values(rest).every((value) => value === undefined)

export function LogsPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const [timeZone] = useTimeZone()
  const [columns, setColumns] = useLogColumns()
  const [isAlerting, setAlerting] = useState(false)
  const any = useQuery(hasLogsQuery(teamId))
  const views = useQuery({ ...viewsQuery(teamId), enabled: search.saved !== undefined })
  const view = views.data?.results.find(({ short_id }) => short_id === search.saved)
  const change = (next: Partial<LogsSearch>) => void navigate({ search: { ...search, ...next }, replace: true })
  const open = (one: SavedView, replace = false) => {
    const filters = fromView(one.filters)
    if (filters === null) return change({ saved: undefined, lost: true })
    const own = fromViewColumns(one.columns)
    if (own !== null) setColumns(own)
    void navigate({ search: onlyThis({ ...filters, saved: one.short_id }), replace })
  }
  const isWaiting = isLinkToView(search)
  useEffect(() => {
    if (isWaiting && view) open(view, true)
    // Once for each link.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isWaiting, view])

  if (any.data?.hasLogs === false) {
    return (
      <LogsScene tab="viewer">
        <Install product="logs" />
      </LogsScene>
    )
  }
  return (
    <LogsScene tab="viewer" isFilling {...(view && { name: view.name })}>
      <LogsViewer
        key={teamId}
        search={search}
        onChange={change}
        actions={
          <>
            {/* An alert is not for one session or person, and must not quietly count all. */}
            {!search.session && !search.person && (
              <IconButton
                variant="secondary"
                label="New alert with these filters"
                icon={<BellPlus size={16} aria-hidden />}
                onClick={() => setAlerting(true)}
              />
            )}
            <SavedViews
              product="logs"
              current={{ filters: toView(search), columns: toViewColumns(columns), summary: summarize(search, timeZone) }}
              summarize={(one) => {
                const filters = fromView(one.filters)
                return filters && summarize(filters, timeZone)
              }}
              onOpen={open}
            />
          </>
        }
      />
      {isAlerting && <AlertWizard filter={toLogsFilter(search)} onClose={() => setAlerting(false)} />}
    </LogsScene>
  )
}
