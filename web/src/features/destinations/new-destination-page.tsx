import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { Send } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { SceneHeader } from '@/components/scene'
import { ErrorState, LoadingState } from '@/components/states'
import { actionQuery } from '@/features/actions/api'
import { eventLabel } from '@/lib/labels'

import { type DestinationFilters, type Template, templatesQuery } from './api'
import { Editor } from './editor'
import { Gallery, KindIcon } from './gallery'

const route = getRouteApi('/signed-in/project/$teamId/destinations/new')

const Back = () => (
  <BackLink to="/project/$teamId/destinations" memoryKey="destinations">
    Destinations
  </BackLink>
)

/** First asks what it shall be. With an action or an event in the address, it sends these. */
export function NewDestinationPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const templates = useQuery(templatesQuery(teamId))
  const action = useQuery({ ...actionQuery(teamId, search.action ?? 0), enabled: search.action !== undefined })
  const template = templates.data?.find(({ id }) => id === search.template)
  const names = [search.action !== undefined && (action.data?.name ?? `action ${search.action}`), search.event !== undefined && eventLabel(search.event)].filter(Boolean).join(' and ')
  if (!template) {
    return (
      <>
        <SceneHeader
          name="New destination"
          icon={<Send size={18} aria-hidden />}
          description={names === '' ? 'Where shall the events go?' : `Where shall it go when “${names}” happens?`}
          back={<Back />}
        />
        <Gallery chosen={search} />
      </>
    )
  }
  // The form starts with the name of the action, so it has to be known.
  if (action.isLoading) return <LoadingState />
  if (action.error) return <ErrorState isPage error={action.error} onRetry={() => void action.refetch()} />
  const filters: DestinationFilters = {
    ...(search.event !== undefined && { events: [{ id: search.event, name: search.event, type: 'events' }] }),
    ...(action.data && { actions: [{ id: action.data.id, name: action.data.name, type: 'actions' }] }),
  }
  return <NewDestination key={template.id} template={template} filters={filters} />
}

function NewDestination({ template, filters }: { template: Template; filters: DestinationFilters }) {
  const teamId = useTeamId()
  const search = route.useSearch()
  const [about, setAbout] = useState({ name: template.name, description: '' })
  return (
    <>
      <SceneHeader
        name={about.name}
        onRename={(name) => {
          setAbout((before) => ({ ...before, name }))
          return Promise.resolve()
        }}
        description={about.description}
        onDescribe={(description) => {
          setAbout((before) => ({ ...before, description }))
          return Promise.resolve()
        }}
        icon={<KindIcon kind={template.id} />}
        back={<Back />}
        actions={
          <Link to="/project/$teamId/destinations/new" params={{ teamId }} search={{ ...search, template: undefined }} className="rounded-sm font-medium text-accent hover:underline">
            Choose another kind
          </Link>
        }
      />
      <Editor template={template} saved={null} about={about} filters={filters} />
    </>
  )
}
