import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link, useNavigate } from '@tanstack/react-router'
import { BadgeCheck, CirclePlay, Eye, EyeOff, Info, Pencil, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { ApiError } from '@/api/request'
import { useTeamId } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Badge } from '@/components/badge'
import { Button, LinkButton } from '@/components/button'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Tooltip } from '@/components/tooltip'
import { TEXT_LINK } from '@/features/auth/layout'
import { formatNumber } from '@/lib/format'
import { describeEvent, propertyLabel } from '@/lib/labels'

import { authorName, definitionQuery, type EventDefinition, eventReferencesQuery, type Kind, type PropertyDefinition } from './api'
import { DefinitionIcon, labelOf, TagList } from './definition-name'
import { DefinitionPanel, statusOf, statusText } from './definition-panel'
import { DeleteDefinition } from './delete-definition'
import { TopProperties } from './event-properties'
import { MatchingEvents } from './matching-events'
import { builtInPrimary } from './primary-property'
import { ReferencesTable } from './references'
import { Divider, Section } from './section'
import { Seen } from './seen'

const eventRoute = getRouteApi('/signed-in/project/$teamId/data-management/events/$definitionId')
const propertyRoute = getRouteApi('/signed-in/project/$teamId/data-management/properties/$definitionId')

const LISTS = {
  event_definitions: { to: '/project/$teamId/data-management/events', key: 'event-definitions', label: 'Event definitions' },
  property_definitions: { to: '/project/$teamId/data-management/properties', key: 'property-definitions', label: 'Property definitions' },
} as const

export function EventDefinitionPage() {
  const { definitionId } = eventRoute.useParams()
  const { edit } = eventRoute.useSearch()
  const navigate = eventRoute.useNavigate()
  const teamId = useTeamId()
  const { data, error, refetch } = useQuery(definitionQuery(teamId, 'event_definitions', definitionId))
  return (
    <Frame kind="event_definitions" item={data} error={error} onRetry={() => void refetch()}>
      {(item) => (
        <View
          kind="event_definitions"
          item={item}
          isEditing={edit === true}
          onEdit={(next) => void navigate({ search: { edit: next || undefined }, replace: true })}
          facts={
            <>
              <Fact title="First seen" help="This is the first time this event was ingested. Event timestamps can be historical, so it may not match the timestamp of the earliest event.">
                {item.created_at === null ? '-' : <Seen value={item.created_at} />}
              </Fact>
              <Fact title="Last seen" help="This is the last time this event was ingested. Event timestamps can be historical, so it may not match the timestamp of the latest event.">
                {item.last_seen_at === null ? '-' : <Seen value={item.last_seen_at} />}
              </Fact>
              <Fact title="30 day queries" help="Number of times this event has been queried in the last 30 days. Results from the cache and lists of events do not count.">
                {item.query_usage_30_day ? formatNumber(item.query_usage_30_day) : '-'}
              </Fact>
              <Fact title="Owner">{item.owner ? authorName(item.owner) : <span className="font-normal text-muted italic">No owner</span>}</Fact>
            </>
          }
          afterStatus={<PrimaryProperty event={item.name} value={item.primary_property ?? null} />}
        >
          <TopProperties event={item.name} />
          <Divider />
          <Usage id={item.id} event={item.name} />
          <Divider />
          <Section title="Matching events" description="This is the list of recent events that match this definition.">
            <MatchingEvents which={{ event: item.name }} />
          </Section>
        </View>
      )}
    </Frame>
  )
}

export function PropertyDefinitionPage() {
  const { definitionId } = propertyRoute.useParams()
  const { edit } = propertyRoute.useSearch()
  const navigate = propertyRoute.useNavigate()
  const teamId = useTeamId()
  const { data, error, refetch } = useQuery(definitionQuery(teamId, 'property_definitions', definitionId))
  return (
    <Frame kind="property_definitions" item={data} error={error} onRetry={() => void refetch()}>
      {(item) => (
        <View
          kind="property_definitions"
          item={item}
          isEditing={edit === true}
          onEdit={(next) => void navigate({ search: { edit: next || undefined }, replace: true })}
          afterStatus={<Fact title="Property type">{item.property_type ?? '-'}</Fact>}
        />
      )}
    </Frame>
  )
}

interface FrameProps<Item> {
  kind: Kind
  item: Item | undefined
  error: Error | null
  onRetry: () => void
  children: (item: Item) => ReactNode
}

function Frame<Item>({ kind, item, error, onRetry, children }: FrameProps<Item>) {
  const list = LISTS[kind]
  if (item) return children(item)
  if (!error) return <LoadingState label="Loading definition…" />
  if (error instanceof ApiError && error.status === 404) {
    return (
      <EmptyState
        isPage
        title={kind === 'event_definitions' ? 'Event not found' : 'Property not found'}
        action={
          <BackLink to={list.to} memoryKey={list.key}>
            {list.label}
          </BackLink>
        }
      >
        The definition may have been deleted. It comes back when your app sends it again.
      </EmptyState>
    )
  }
  return <ErrorState isPage error={error} onRetry={onRetry} />
}

function Fact({ title, help, children }: { title: string; help?: string; children: ReactNode }) {
  return (
    <div className="flex min-w-48 flex-1 basis-48 flex-col gap-0.5">
      <dt className="flex items-center gap-1 text-xs font-medium text-muted">
        {title}
        {help !== undefined && (
          <Tooltip content={help}>
            <button type="button" aria-label={`About: ${title}`} className="rounded-sm">
              <Info size={12} aria-hidden />
            </button>
          </Tooltip>
        )}
      </dt>
      <dd className="font-semibold">{children}</dd>
    </div>
  )
}

const LOOKS = {
  verified: { tone: 'success', icon: BadgeCheck, label: 'Verified' },
  hidden: { tone: 'danger', icon: EyeOff, label: 'Hidden' },
  visible: { tone: undefined, icon: Eye, label: 'Visible' },
} as const

function PrimaryProperty({ event, value }: { event: string; value: string | null }) {
  const builtIn = builtInPrimary(event)
  const name = builtIn ?? value
  return (
    <Fact title="Primary property">
      {name === null ? (
        '-'
      ) : (
        <span className="flex flex-wrap items-center gap-1.5">
          <span className="wrap-anywhere">{propertyLabel(name)}</span>
          {builtIn !== null && <Badge>Built-in</Badge>}
        </span>
      )}
      <p className="mt-1 text-xs font-normal text-muted italic">The one property that best sums up an event of this name.</p>
    </Fact>
  )
}

interface ViewProps {
  kind: Kind
  item: EventDefinition | PropertyDefinition
  isEditing: boolean
  onEdit: (isEditing: boolean) => void
  facts?: ReactNode
  afterStatus?: ReactNode
  children?: ReactNode
}

function View({ kind, item, isEditing, onEdit, facts, afterStatus, children }: ViewProps) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [asking, setAsking] = useState(false)
  const isEvent = kind === 'event_definitions'
  const noun = isEvent ? 'event' : 'property'
  const label = labelOf(kind, item.name)
  const list = LISTS[kind]
  const status = statusOf(item)
  const { tone, icon: StatusIcon, label: statusName } = LOOKS[status]
  const description = item.description || (isEvent ? describeEvent(item.name) : undefined)
  useRecent(isEvent ? 'event_definition' : 'property_definition', item.id, item.name)
  return (
    <>
      <SceneHeader
        name={label}
        canEdit={false}
        icon={<DefinitionIcon kind={kind} item={item} size={20} />}
        back={
          <BackLink to={list.to} memoryKey={list.key}>
            {list.label}
          </BackLink>
        }
        actions={
          <>
            <StarButton
              type={isEvent ? 'event_definition' : 'property_definition'}
              ref={item.id}
              name={label}
              href={`/project/${teamId}/data-management/${isEvent ? 'events' : 'properties'}/${encodeURIComponent(item.id)}`}
            />
            {isEvent && (
              <LinkButton
                size="sm"
                icon={<CirclePlay size={14} aria-hidden />}
                to="/project/$teamId/replay"
                params={{ teamId }}
                search={{ events: [item.name] }}
              >
                View recordings
              </LinkButton>
            )}
            <Button size="sm" variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setAsking(true)}>
              Delete
            </Button>
            <Button size="sm" icon={<Pencil size={14} aria-hidden />} onClick={() => onEdit(true)}>
              Edit
            </Button>
          </>
        }
      />
      <div className="flex flex-col gap-2">
        {label !== item.name && (
          <div className="flex flex-wrap items-center gap-2 text-muted">
            {isEvent ? 'Event name:' : 'Property name:'}
            <Badge>
              <span className="font-mono">{item.name}</span>
            </Badge>
          </div>
        )}
        <h2 className="text-xs font-medium text-muted">Description</h2>
        {description ? (
          <p className="max-w-3xl whitespace-pre-line wrap-anywhere">{description}</p>
        ) : (
          <button type="button" onClick={() => onEdit(true)} className="self-start rounded-sm text-left text-muted italic hover:underline">
            Add a description for this {noun}
          </button>
        )}
        {item.tags.length > 0 && <TagList tags={item.tags} />}
      </div>
      <Divider />
      <dl className="flex flex-wrap gap-4">
        {facts}
        <Fact title="Verification status">
          <Badge {...(tone && { tone })}>
            <StatusIcon size={12} className="mr-1" aria-hidden />
            {statusName}
          </Badge>
          <p className="mt-1 text-xs font-normal text-muted italic">{statusText(status, noun)}</p>
        </Fact>
        {afterStatus}
      </dl>
      {children && (
        <>
          <Divider />
          {children}
        </>
      )}
      <DefinitionPanel kind={kind} item={isEditing ? item : null} onClose={() => onEdit(false)} />
      <DeleteDefinition
        kind={kind}
        item={item}
        open={asking}
        onClose={() => setAsking(false)}
        onDeleted={() => void navigate({ to: list.to, params: { teamId } })}
      />
    </>
  )
}

/** Everything that uses the event, each kind in its own table. */
function Usage({ id, event }: { id: string; event: string }) {
  const teamId = useTeamId()
  const { data, error, refetch } = useQuery(eventReferencesQuery(teamId, id))
  const table = (types: string[], label: string, empty: string) => (
    <ReferencesTable
      label={label}
      references={data?.filter(({ type }) => types.includes(type))}
      error={error}
      onRetry={() => void refetch()}
      empty={empty}
      hideType={types.length === 1}
    />
  )
  return (
    <>
      <Section title="Insights using event">{table(['insight'], 'Insights using event', 'No insights found')}</Section>
      <Divider />
      <Section title="Experiments using event">{table(['experiment'], 'Experiments using event', 'No experiments found')}</Section>
      <Divider />
      <Section
        title="Connected destinations"
        description="Get notified via Slack, webhooks or more whenever this event is captured."
        actions={
          <Link to="/project/$teamId/destinations/new" params={{ teamId }} search={{ event }} className={TEXT_LINK}>
            New destination
          </Link>
        }
      >
        {table(['destination'], 'Connected destinations', 'No destinations found')}
      </Section>
      <Divider />
      <Section title="Actions and cohorts using event">{table(['action', 'cohort'], 'Actions and cohorts using event', 'No actions or cohorts found')}</Section>
    </>
  )
}
