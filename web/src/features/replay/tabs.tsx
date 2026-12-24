import { Link } from '@tanstack/react-router'

import { useTeamId } from '@/app/session'
import { rememberedSearch } from '@/lib/list-memory'

import type { Filters } from './filters'
import type { CollectionsSearch } from './routes'

/** The list remembers its filters under this name. */
export const MEMORY = 'replay'

/** The same for the collections. */
export const COLLECTIONS_MEMORY = 'replay-collections'

const LOOK =
  'flex h-8 flex-1 items-center justify-center rounded-md font-medium text-muted hover:text-text aria-[current=page]:bg-surface aria-[current=page]:text-text aria-[current=page]:shadow-popup'

/** Between all recordings and the collections. Both have an address, so these are links. */
export function ReplayTabs({ current }: { current: 'all' | 'collections' }) {
  const teamId = useTeamId()
  return (
    <nav aria-label="Session replay" className="flex shrink-0 gap-1 rounded-lg bg-sunken p-0.5">
      <Link
        to="/project/$teamId/replay"
        params={{ teamId }}
        search={rememberedSearch<Filters>(teamId, MEMORY) ?? {}}
        aria-current={current === 'all' ? 'page' : undefined}
        activeProps={{}}
        // The address of the collections begins with the other one.
        activeOptions={{ exact: true }}
        className={LOOK}
      >
        All recordings
      </Link>
      <Link
        to="/project/$teamId/replay/playlists"
        params={{ teamId }}
        search={rememberedSearch<CollectionsSearch>(teamId, COLLECTIONS_MEMORY) ?? {}}
        aria-current={current === 'collections' ? 'page' : undefined}
        activeProps={{}}
        // The address of the collections begins with the other one.
        activeOptions={{ exact: true }}
        className={LOOK}
      >
        Collections
      </Link>
    </nav>
  )
}
