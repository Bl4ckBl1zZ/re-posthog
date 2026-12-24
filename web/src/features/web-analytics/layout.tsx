import { Link, Outlet, useNavigate } from '@tanstack/react-router'
import { FileArchive, Split, UserRoundX } from 'lucide-react'

import { useCurrentProject, useTeamId } from '@/app/session'
import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { formatNumber } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'

import { useOnline } from './api'
import { exportAll } from './exports'
import { ToggleButton } from './filter-bar'
import { useHealth } from './health'
import { useLinkedPreset } from './presets'
import { REMEMBERED } from './search'
import { useWebState } from './use-search'

const TABS = [
  { label: 'Web analytics', to: '/project/$teamId/web' },
  { label: 'Web vitals', to: '/project/$teamId/web/web-vitals' },
  { label: 'Page reports', to: '/project/$teamId/web/page-reports' },
  { label: 'Live', to: '/project/$teamId/web/live' },
  { label: 'Sessions', to: '/project/$teamId/web/sessions' },
  { label: 'Installation Health', to: '/project/$teamId/web/health' },
] as const

function TabLink({ label, to, position }: (typeof TABS)[number] & { position: number }) {
  const teamId = useTeamId()
  const { search } = useWebState()
  const navigate = useNavigate()
  const { hasUrgent } = useHealth()
  useShortcut(`mod+alt+${position}`, `Tab “${label}”`, () => void navigate({ to, params: { teamId }, search }), { group: 'Web analytics' })
  const warns = to === '/project/$teamId/web/health' && hasUrgent
  return (
    <li>
      <Link
        to={to}
        params={{ teamId }}
        search={search}
        activeOptions={{ exact: true, includeSearch: false }}
        className="flex h-9 items-center gap-1.5 border-b-2 border-transparent font-medium whitespace-nowrap text-muted outline-offset-[-2px] hover:text-text aria-[current=page]:border-accent aria-[current=page]:text-text"
      >
        {label}
        {warns && (
          <span className="flex size-4 items-center justify-center rounded-full bg-danger-soft text-xs font-bold text-danger">
            <span aria-hidden>!</span>
            <span className="sr-only">Needs attention</span>
          </span>
        )}
      </Link>
    </li>
  )
}

function Online() {
  const teamId = useTeamId()
  const online = useOnline(teamId)
  const { search } = useWebState()
  if (online === undefined) return null
  return (
    <Link
      to="/project/$teamId/web/live"
      params={{ teamId }}
      search={search}
      title="People who sent something in the last 5 minutes. Opens the live page."
      className="mr-2 flex h-8 items-center gap-2 hover:underline"
    >
      <span aria-hidden className="size-2 rounded-full bg-success" />
      <span>
        <strong className="tabular-nums">{formatNumber(online)}</strong> online now
      </span>
    </Link>
  )
}

export function WebLayout() {
  const { team } = useCurrentProject()
  const { search, change } = useWebState()
  const navigate = useNavigate()
  useListMemory({
    key: 'web',
    search,
    // What was remembered is no step that the Back button should undo.
    navigate: (next) => void navigate({ to: '.', search: next, replace: true }),
    keep: REMEMBERED,
  })
  useLinkedPreset()
  return (
    <>
      <SceneHeader
        name="Web analytics"
        actions={
          <>
            <Online />
            <ToggleButton
              label="Filter test accounts"
              icon={<UserRoundX size={14} aria-hidden />}
              title="Leaves out internal and test users, as the settings of the project say who they are"
              isOn={search.external ?? false}
              onChange={(external) => change({ external })}
            />
          </>
        }
      />
      <ScenePanel>
        <ScenePanelSection>
          <ScenePanelAction icon={<FileArchive size={16} aria-hidden />} label="Export all as CSV (.zip)" onClick={exportAll} />
          <ScenePanelAction
            icon={<Split size={16} aria-hidden />}
            label="Session Attribution Explorer"
            href={`/project/${team.id}/web/session-attribution-explorer`}
          />
        </ScenePanelSection>
      </ScenePanel>
      <nav aria-label="Web analytics" className="relative mb-2 overflow-x-auto border-b border-line">
        <ul className="flex gap-4">
          {TABS.map((tab, index) => (
            <TabLink key={tab.to} {...tab} position={index + 1} />
          ))}
        </ul>
      </nav>
      <Outlet />
    </>
  )
}
