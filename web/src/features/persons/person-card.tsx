import { Popover as Base } from '@base-ui/react/popover'
import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ExternalLink, Play } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { POPUP } from '@/components/popup'
import { ErrorState, LoadingState } from '@/components/states'
import { cx } from '@/lib/cx'

import { type Person, personOfIdQuery, personQuery } from './api'
import { bestId } from './names'
import { usePersonName } from './person-name'
import { PropertiesTable } from './properties-table'

export interface NamedPerson {
  /** The UUID, if it is known. */
  id?: string
  distinctId: string
  /** With them, nothing is asked to find the name. */
  properties?: Record<string, unknown>
}

interface PersonNameProps {
  person?: NamedPerson | undefined
  /** Only the text: inside of a link or button, and where there is no room for a card. */
  plain?: boolean
}

/** Colour of the round picture. The same person always has the same. */
const LOOKS = ['bg-accent-soft text-accent', 'bg-success-soft text-success', 'bg-warning-soft text-warning', 'bg-danger-soft text-danger', 'bg-sunken text-text']

/** The first letter of a name, as a picture. */
export function PersonPicture({ name, size = 'md' }: { name: string; size?: 'md' | 'lg' }) {
  let sum = 0
  for (const letter of name) sum = (sum * 33 + (letter.codePointAt(0) ?? 0)) % 100_003
  return (
    <span
      aria-hidden
      className={cx('inline-flex shrink-0 items-center justify-center rounded-full font-semibold uppercase', size === 'md' ? 'size-6 text-xs' : 'size-8 text-base', LOOKS[sum % LOOKS.length])}
    >
      {[...name.trim()][0] ?? '?'}
    </span>
  )
}

/**
 * The name of a person. A click opens a card with the properties and the way to the person and the
 * recordings; a second click goes to the person, and so does a middle click in a new tab. `Unknown` without a person.
 */
export function PersonName({ person, plain = false }: PersonNameProps) {
  const teamId = useTeamId()
  const [open, setOpen] = useState(false)
  const distinctId = person?.distinctId ?? ''
  const { name, isId } = usePersonName(teamId, person)
  if (!person || (distinctId === '' && person.id === undefined)) return <span className="text-muted">Unknown</span>
  const text = <span className={cx('wrap-anywhere', isId && 'font-mono text-xs')}>{name}</span>
  if (plain) return <span title={distinctId}>{text}</span>
  const link =
    person.id === undefined ? (
      <Link to="/project/$teamId/person/$distinctId" params={{ teamId, distinctId }} />
    ) : (
      <Link to="/project/$teamId/persons/$personId" params={{ teamId, personId: person.id }} />
    )
  return (
    <Base.Root open={open} onOpenChange={setOpen}>
      <Base.Trigger
        nativeButton={false}
        render={link}
        title={distinctId}
        onClick={(event) => {
          // The browser opens a new tab.
          if (event.metaKey || event.ctrlKey || event.shiftKey) event.preventBaseUIHandler()
          // The card is open already: go there.
          else if (!open) event.preventDefault()
        }}
        className="max-w-full rounded-sm text-left hover:text-accent hover:underline data-popup-open:text-accent"
      >
        {text}
      </Base.Trigger>
      <Base.Portal>
        <Base.Positioner side="top" align="start" sideOffset={6} collisionPadding={8} className="z-50">
          <Base.Popup aria-label={`About ${name}`} className={cx(POPUP, 'flex max-h-[min(20rem,var(--available-height))] w-[min(36rem,var(--available-width))] flex-col')}>
            <PersonCard person={person} onLeave={() => setOpen(false)} />
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}

function PersonCard({ person, onLeave }: { person: NamedPerson; onLeave: () => void }) {
  const teamId = useTeamId()
  const { id, distinctId } = person
  const byId = useQuery({ ...personQuery(teamId, id ?? ''), enabled: id !== undefined, staleTime: 60_000 })
  const byDistinctId = useQuery({ ...personOfIdQuery(teamId, distinctId), enabled: id === undefined, staleTime: 60_000 })
  const { data, error, refetch } = id === undefined ? byDistinctId : byId
  if (data) return <Known person={data} onLeave={onLeave} />
  const isGone = data === null || (error !== null && 'status' in error && error.status === 404)
  if (isGone) return <NoProfile distinctId={distinctId} onLeave={onLeave} />
  if (error) return <ErrorState error={error} onRetry={() => void refetch()} />
  return <LoadingState label="Loading person…" />
}

function Known({ person, onLeave }: { person: Person; onLeave: () => void }) {
  const teamId = useTeamId()
  const params = { teamId, personId: person.uuid }
  return (
    <>
      <div className="flex min-h-10 shrink-0 items-center gap-1 border-b border-line px-3 py-1.5">
        <Link to="/project/$teamId/persons/$personId" params={params} onClick={onLeave} className="mr-auto flex min-w-0 items-center gap-2 font-semibold hover:text-accent">
          <PersonPicture name={person.name} />
          <span className="truncate">{person.name}</span>
        </Link>
        <LinkButton size="sm" variant="ghost" icon={<Play size={14} aria-hidden />} to="/project/$teamId/persons/$personId" params={params} search={{ tab: 'recordings' }} onClick={onLeave}>
          Recordings
        </LinkButton>
        <CopyButton text={bestId(person.distinct_ids) ?? person.uuid} label="Copy distinct ID" />
        <LinkButton size="sm" variant="ghost" icon={<ExternalLink size={14} aria-hidden />} to="/project/$teamId/persons/$personId" params={params} target="_blank" aria-label="Open in new tab" title="Open in new tab" />
      </div>
      <div className="min-h-0 overflow-y-auto">
        <PropertiesTable embedded kind="person" label={`Properties of ${person.name}`} properties={person.properties} />
      </div>
    </>
  )
}

/** The person was deleted, or the events were sent without one. */
function NoProfile({ distinctId, onLeave }: { distinctId: string; onLeave: () => void }) {
  const teamId = useTeamId()
  const filters = [{ type: 'event_metadata' as const, key: 'distinct_id', operator: 'exact' as const, value: [distinctId] }]
  return (
    <Note title="No profile associated with this ID">
      <p className="text-muted">
        A profile holds the properties of a person and follows them across devices. It is made when your app identifies someone or
        sets a property.
      </p>
      <div>
        <LinkButton size="sm" to="/project/$teamId/activity/explore" params={{ teamId }} search={{ filters }} onClick={onLeave}>
          View events
        </LinkButton>
      </div>
    </Note>
  )
}

function Note({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-2 p-4">
      <p className="font-semibold">{title}</p>
      {children}
    </div>
  )
}
