import { Link } from '@tanstack/react-router'

import { useTeamId } from '@/app/session'

const PAGES = [
  { to: '/project/$teamId/data-management/events', label: 'Event definitions' },
  { to: '/project/$teamId/data-management/properties', label: 'Property definitions' },
] as const

/** Stands above the title, as both pages belong together. */
export function DefinitionTabs() {
  const teamId = useTeamId()
  return (
    <nav aria-label="Data management" className="mb-3 flex gap-4 border-b border-line">
      {PAGES.map(({ to, label }) => (
        <Link
          key={to}
          to={to}
          params={{ teamId }}
          className="-mb-px flex h-9 items-center border-b-2 border-transparent font-medium text-muted hover:text-text aria-[current=page]:border-accent aria-[current=page]:text-text"
        >
          {label}
        </Link>
      ))}
    </nav>
  )
}
