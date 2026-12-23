import { Link, Outlet } from '@tanstack/react-router'

import { useTeamId } from '@/app/session'
import { PageHeader } from '@/components/page'
import { formatNumber } from '@/lib/format'

import { useOnline } from './api'
import { useWebState } from './use-search'

const PAGES = [
  { label: 'Overview', to: '/project/$teamId/web' },
  { label: 'Live', to: '/project/$teamId/web/live' },
  { label: 'Sessions', to: '/project/$teamId/web/sessions' },
  { label: 'Web vitals', to: '/project/$teamId/web/web-vitals' },
  { label: 'Session attribution', to: '/project/$teamId/web/session-attribution-explorer' },
] as const

export function WebLayout() {
  const teamId = useTeamId()
  const online = useOnline(teamId)
  const { search } = useWebState()
  return (
    <>
      <PageHeader
        title="Web analytics"
        actions={
          online !== undefined && (
            <Link to="/project/$teamId/web/live" params={{ teamId }} className="flex items-center gap-2 hover:underline">
              <span aria-hidden className="size-2 rounded-full bg-success" />
              <span>
                <strong className="tabular-nums">{formatNumber(online)}</strong> online now
              </span>
            </Link>
          )
        }
      />
      <nav aria-label="Web analytics" className="mb-4 overflow-x-auto border-b border-line">
        <ul className="flex gap-4">
          {PAGES.map(({ label, to }) => (
            <li key={to}>
              <Link
                to={to}
                params={{ teamId }}
                search={search}
                activeOptions={{ exact: true, includeSearch: false }}
                className="flex h-9 items-center border-b-2 border-transparent whitespace-nowrap text-muted outline-offset-[-2px] hover:text-text aria-[current=page]:border-accent aria-[current=page]:font-medium aria-[current=page]:text-text"
              >
                {label}
              </Link>
            </li>
          ))}
        </ul>
      </nav>
      <Outlet />
    </>
  )
}
