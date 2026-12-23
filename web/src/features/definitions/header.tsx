import { Link } from '@tanstack/react-router'

import { useTeamId } from '@/app/session'
import { PageHeader } from '@/components/page'

const PAGES = [
  { to: '/project/$teamId/data-management/events', label: 'Events' },
  { to: '/project/$teamId/data-management/properties', label: 'Properties' },
  { to: '/project/$teamId/data-management/ingestion-warnings', label: 'Ingestion warnings' },
] as const

export function DefinitionsHeader() {
  const teamId = useTeamId()
  return (
    <>
      <PageHeader
        title="Definitions"
        description="What your events and properties mean. They appear here by themselves when your app sends them."
      />
      <nav aria-label="Definitions" className="mb-4 flex gap-4 border-b border-line">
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
    </>
  )
}
