import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ChevronDown, Merge, Split, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { ApiError } from '@/api/request'
import { StarButton, useRecent } from '@/app/star'
import { useTeamId } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { Popover } from '@/components/popover'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { Tooltip } from '@/components/tooltip'
import { History } from '@/features/discussion'
import type { EventSearch } from '@/features/events/event-search'
import { EventsTable } from '@/features/events/events-table'
import { RecordingsFor } from '@/features/replay/recordings-list'
import { formatNumber } from '@/lib/format'

import { type Person, personQuery, setPersonProperty, unsetPersonProperty } from './api'
import { EventsOf } from './events-of'
import { FlagsOf } from './flags-of'
import { LogsOf } from './logs-of'
import { bestId } from './names'
import { DeletePerson, MergePerson, SplitPerson } from './person-actions'
import { PersonPicture } from './person-card'
import { PersonCohorts, PersonGroups, PersonIds, RecordingsAreOff } from './person-tabs'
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

const EXCEPTIONS = ['properties.$exception_types -- Type', 'properties.$exception_values -- Message', 'coalesce(properties.$current_url, properties.$screen_name) -- URL / Screen', 'properties.$lib', 'timestamp']
const SURVEYS = ['properties.$survey_name', 'properties.$lib', 'timestamp']

function Loaded({ person }: { person: Person }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { tab = 'properties', ...search } = route.useSearch()
  const navigate = route.useNavigate()
  const [action, setAction] = useState<'merge' | 'split' | 'delete' | null>(null)
  const { uuid, name } = person
  useRecent('person', uuid, name)
  const keep = (next: Person) => client.setQueryData(personQuery(teamId, uuid).queryKey, next)
  const close = () => setAction(null)
  const change = (next: Partial<EventSearch>) => void navigate({ search: (before) => ({ ...before, ...next }) })
  const events = {
    search,
    onChange: change,
    scope: { personId: uuid },
    scopeSql: [`person_id = '${uuid}'`],
    replay: { person: uuid },
  }
  const splitButton = person.distinct_ids.length > 1 && (
    <Button icon={<Split size={14} aria-hidden />} onClick={() => setAction('split')}>
      Split IDs
    </Button>
  )
  return (
    <>
      <SceneHeader
        name={name}
        icon={<PersonPicture name={name} size="lg" />}
        back={
          <BackLink to="/project/$teamId/persons" memoryKey="persons">
            Persons
          </BackLink>
        }
        actions={
          <>
            <StarButton type="person" ref={uuid} name={name} href={`persons/${uuid}`} />
            <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setAction('delete')}>
              Delete person
            </Button>
            {splitButton}
            <Button icon={<Merge size={14} aria-hidden />} onClick={() => setAction('merge')}>
              Merge
            </Button>
          </>
        }
      >
        <Caption person={person} />
      </SceneHeader>
      <Tabs
        label="About this person"
        value={tab}
        // The filters belong to the events of one tab.
        onChange={(next) => void navigate({ search: { tab: next } })}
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
          { value: 'events', label: 'Events', content: <EventsOf {...events} hidePerson label={`Events of ${name}`} context="person-events" /> },
          {
            value: 'recordings',
            label: 'Recordings',
            content: (
              <>
                <RecordingsAreOff />
                <RecordingsFor filter={{ person: uuid }} />
              </>
            ),
          },
          { value: 'logs', label: 'Logs', content: <LogsOf person={uuid} /> },
          {
            value: 'exceptions',
            label: 'Exceptions',
            content: <EventsTable {...events} canReset label={`Exceptions of ${name}`} context="person-exceptions" onlyEvent="$exception" defaults={{ columns: EXCEPTIONS, date_from: '-24h' }} />,
          },
          {
            value: 'surveys',
            label: 'Surveys',
            content: <EventsTable {...events} canReset label={`Survey answers of ${name}`} context="person-surveys" onlyEvent="survey sent" defaults={{ columns: SURVEYS, date_from: '-90d' }} />,
          },
          { value: 'cohorts', label: 'Cohorts', content: <PersonCohorts person={person} /> },
          { value: 'groups', label: 'Related groups', about: 'Groups that have shared events with this person.', content: <PersonGroups person={person} /> },
          { value: 'flags', label: 'Feature flags', content: <FlagsOf label={`Feature flags of ${name}`} distinctIds={person.distinct_ids} /> },
          { value: 'ids', label: 'Distinct IDs', content: <PersonIds person={person} action={splitButton || undefined} /> },
          {
            value: 'history',
            label: 'History',
            content: (
              <div className="flex flex-col gap-3">
                <Banner tone="info">This page only shows changes made by users in this app. Automatic changes from the API aren&apos;t shown here.</Banner>
                <History scope="Person" itemId={uuid} />
              </div>
            ),
          },
        ]}
      />
      <MergePerson person={person} open={action === 'merge'} onClose={close} />
      <SplitPerson person={person} open={action === 'split'} onClose={close} />
      <DeletePerson person={person} open={action === 'delete'} onClose={close} />
    </>
  )
}

/** The best ID with the way to the others, since when, and whether other persons can still be merged in. */
function Caption({ person }: { person: Person }) {
  const ids = person.distinct_ids
  const best = bestId(ids) ?? person.uuid
  const others = ids.filter((id) => id !== best)
  return (
    <div className="flex flex-wrap items-center gap-x-5 gap-y-1">
      <span className="flex min-w-0 items-center gap-1">
        <span className="text-muted">IDs:</span>
        <span className="max-w-80 truncate font-mono text-xs" title={best}>
          {best}
        </span>
        <CopyButton text={best} label="Copy distinct ID" />
        {others.length > 0 && (
          <Popover
            label="Other distinct IDs"
            trigger={
              <Button size="sm">
                +{formatNumber(others.length)}
                <ChevronDown size={12} aria-hidden />
              </Button>
            }
          >
            <ul className="flex max-h-80 w-96 max-w-full flex-col overflow-y-auto p-1">
              {others.slice(0, 200).map((id) => (
                <li key={id} className="flex items-center gap-1 rounded-sm pl-2 hover:bg-sunken">
                  <span className="min-w-0 flex-1 truncate font-mono text-xs" title={id}>
                    {id}
                  </span>
                  <CopyButton text={id} label="Copy distinct ID" />
                </li>
              ))}
              {others.length > 200 && <li className="px-2 py-1 text-xs text-muted">The tab “Distinct IDs” has all of them.</li>}
            </ul>
          </Popover>
        )}
      </span>
      <span>
        <span className="text-muted">First seen:</span> <TimeAgo value={person.created_at} />
      </span>
      <span>
        <span className="text-muted">Merge restrictions:</span>{' '}
        <Tooltip
          content={
            person.is_identified
              ? 'This person was identified, so your app cannot merge it into another one with identify or alias.'
              : 'This person was not identified yet, so it can become a part of another one.'
          }
        >
          <span tabIndex={0} className="rounded-sm underline decoration-dotted underline-offset-2">
            {person.is_identified ? 'applied' : 'none'}
          </span>
        </Tooltip>
      </span>
    </div>
  )
}
