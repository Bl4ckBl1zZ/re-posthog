import { Link } from '@tanstack/react-router'
import type { ReactNode } from 'react'

import { useTeamId } from '@/app/session'
import { SceneHeader } from '@/components/scene'
import { cx } from '@/lib/cx'

const TABS = [
  { value: 'viewer', label: 'Viewer', to: '/project/$teamId/logs' },
  { value: 'alerts', label: 'Alerts', to: '/project/$teamId/logs/alerts' },
  { value: 'sql', label: 'SQL', to: '/project/$teamId/logs/sql' },
  { value: 'configuration', label: 'Configuration', to: '/project/$teamId/logs/settings' },
] as const

/** Name and tabs of the pages for logs. Each tab has an address of its own. */
export function LogsScene({
  tab,
  name = 'Logs',
  isFilling = false,
  children,
}: {
  tab: (typeof TABS)[number]['value']
  name?: string
  /** The page is as high as the window, and its parts scroll by themselves. */
  isFilling?: boolean
  children: ReactNode
}) {
  const teamId = useTeamId()
  return (
    <div className={cx('flex flex-col', isFilling && 'md:h-[calc(100dvh-2.5rem)] md:min-h-150')}>
      <SceneHeader name={name} />
      <nav aria-label="Logs" className="mb-3 flex shrink-0 gap-4 overflow-x-auto border-b border-line">
        {TABS.map(({ value, label, to }) => (
          <Link
            key={value}
            to={to}
            params={{ teamId }}
            aria-current={value === tab ? 'page' : undefined}
            className="-mb-px flex h-9 shrink-0 items-center border-b-2 border-transparent font-medium text-muted outline-offset-[-2px] hover:text-text aria-[current=page]:border-accent aria-[current=page]:text-text"
          >
            {label}
          </Link>
        ))}
      </nav>
      {children}
    </div>
  )
}
