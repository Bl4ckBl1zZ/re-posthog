import { getRouteApi } from '@tanstack/react-router'
import { Users } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { SceneHeader } from '@/components/scene'
import { EmptyState } from '@/components/states'
import { useListMemory } from '@/lib/list-memory'

import { PeopleTabs } from './people-tabs'
import { PersonsTable } from './persons-table'
import { PEOPLE_KEYS } from './search'

const route = getRouteApi('/signed-in/project/$teamId/persons')
/** What the SDKs make for a session. */
const SESSION = /^[\da-f]{8}-[\da-f]{4}-7[\da-f]{3}-[\da-f]{4}-[\da-f]{12}$/i

export function PersonsPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  useListMemory({ key: 'persons', search, navigate: (next) => void navigate({ search: next, replace: true }), keep: [...PEOPLE_KEYS] })
  const q = search.q ?? ''
  const isNarrow = q !== '' || (search.filters ?? []).length > 0
  return (
    <>
      <PeopleTabs teamId={teamId} />
      <SceneHeader name="Persons" icon={<Users size={20} aria-hidden />} description="A catalog of identified persons and your anonymous users with a profile." />
      <PersonsTable
        canSelect
        search={search}
        // Typing does not fill the history of the browser.
        onChange={(change) => void navigate({ search: (before) => ({ ...before, ...change }), replace: Object.keys(change).length === 1 && 'q' in change })}
        empty={
          SESSION.test(q) ? (
            <EmptyState
              icon={<Users size={20} aria-hidden />}
              title="No persons found"
              action={
                <span className="flex flex-wrap justify-center gap-2">
                  <LinkButton to="/project/$teamId/replay/$sessionId" params={{ teamId, sessionId: q }}>
                    View recording
                  </LinkButton>
                  <LinkButton to="/project/$teamId/activity/sessions/$sessionId" params={{ teamId, sessionId: q }}>
                    View session
                  </LinkButton>
                </span>
              }
            >
              Looking for a session? This looks like a session ID.
            </EmptyState>
          ) : isNarrow ? (
            <EmptyState title="No persons found">Try another search, or remove a filter.</EmptyState>
          ) : (
            <EmptyState
              icon={<Users size={20} aria-hidden />}
              title="No persons yet"
              action={
                <LinkButton to="/project/$teamId/settings/install" params={{ teamId }}>
                  How to send events
                </LinkButton>
              }
            >
              A person appears when your app identifies someone or sets a property.
            </EmptyState>
          )
        }
      />
    </>
  )
}
