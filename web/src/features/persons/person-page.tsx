import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { Merge, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { ApiError } from '@/api/request'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, LinkButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { PageHeader } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'

import { peopleKey, type Person, personQuery, setPersonProperty, unsetPersonProperty } from './api'
import { EventList } from './event-list'
import { DeletePerson, MergePerson } from './person-actions'
import { PersonCohorts, PersonFlags, PersonGroups, PersonIds, PersonRecordings } from './person-tabs'
import { PropertiesTable } from './properties-table'

const route = getRouteApi('/signed-in/project/$teamId/persons/$personId')

export function PersonPage() {
  const teamId = useTeamId()
  const { personId } = route.useParams()
  const person = useQuery(personQuery(teamId, personId))
  if (person.data) return <Loaded key={person.data.uuid} person={person.data} />
  if (person.error instanceof ApiError && person.error.status === 404) {
    return (
      <EmptyState
        isPage
        title="This person does not exist"
        action={
          <LinkButton to="/project/$teamId/persons" params={{ teamId }}>
            All persons
          </LinkButton>
        }
      >
        It may have been deleted, or merged into another one.
      </EmptyState>
    )
  }
  if (person.error) return <ErrorState isPage error={person.error} onRetry={() => void person.refetch()} />
  return <LoadingState />
}

function Loaded({ person }: { person: Person }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { tab = 'properties' } = route.useSearch()
  const navigate = route.useNavigate()
  const [action, setAction] = useState<'merge' | 'delete' | null>(null)
  const { uuid, name } = person
  const keep = (next: Person) => client.setQueryData(personQuery(teamId, uuid).queryKey, next)
  const close = () => setAction(null)
  return (
    <>
      <PageHeader
        title={name}
        back={
          <Link to="/project/$teamId/persons" params={{ teamId }} className="hover:text-text hover:underline">
            Persons
          </Link>
        }
        description={
          <span className="flex flex-wrap items-center gap-2">
            <Badge>{person.is_identified ? 'Identified' : 'Anonymous'}</Badge>
            <span>
              First seen <TimeAgo value={person.created_at} />
            </span>
          </span>
        }
        actions={
          <>
            <Button icon={<Merge size={14} aria-hidden />} onClick={() => setAction('merge')}>
              Merge
            </Button>
            <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setAction('delete')}>
              Delete
            </Button>
          </>
        }
      />
      <div className="mb-4 max-w-md">
        <CopyField value={uuid} label="person ID" />
      </div>
      <Tabs
        label="About this person"
        value={tab}
        onChange={(next) => void navigate({ search: { tab: next }, replace: true })}
        tabs={[
          {
            value: 'properties',
            label: 'Properties',
            content: (
              <PropertiesTable
                tools
                kind="person"
                label={`Properties of ${name}`}
                properties={person.properties}
                onSet={(key, value) => setPersonProperty(teamId, uuid, key, value).then(keep)}
                onUnset={(key) => unsetPersonProperty(teamId, uuid, key).then(keep)}
              />
            ),
          },
          {
            value: 'events',
            label: 'Events',
            content: <EventList label={`Events of ${name}`} scope={{ personId: uuid }} />,
          },
          { value: 'recordings', label: 'Recordings', content: <PersonRecordings person={person} /> },
          { value: 'groups', label: 'Groups', content: <PersonGroups person={person} /> },
          { value: 'cohorts', label: 'Cohorts', content: <PersonCohorts person={person} /> },
          { value: 'flags', label: 'Feature flags', content: <PersonFlags person={person} /> },
          {
            value: 'ids',
            label: `Distinct IDs (${person.distinct_ids.length})`,
            content: (
              <PersonIds person={person} onSplit={() => client.invalidateQueries({ queryKey: peopleKey(teamId) })} />
            ),
          },
        ]}
      />
      <MergePerson person={person} open={action === 'merge'} onClose={close} />
      <DeletePerson person={person} open={action === 'delete'} onClose={close} />
    </>
  )
}
