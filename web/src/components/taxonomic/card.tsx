import { BadgeCheck, ExternalLink, Pin, PinOff } from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'

import { cx } from '@/lib/cx'
import { formatRelative } from '@/lib/format'
import { describeEvent, describeProperty, examplesOf } from '@/lib/labels'

import { Badge } from '../badge'
import { Button } from '../button'
import type { Entry } from './groups'

const WIDTH = 296

const TYPES: Partial<Record<Entry['item']['group'], string>> = {
  events: 'Event',
  actions: 'Action',
  cohorts: 'Cohort',
  flags: 'Feature flag',
  feature_flags: 'Value of a feature flag',
  event_properties: 'Event property',
  person_properties: 'Person property',
  group_properties: 'Group property',
  session_properties: 'Session property',
  elements: 'Part of a clicked element',
  page_urls: 'Address of a page',
  screens: 'Screen of an app',
  autocapture_texts: 'Text that was clicked',
  email_addresses: 'Email address',
}

/** Where a thing of the list has its own page. */
function pageOf(teamId: number, { item }: Entry): string | null {
  const project = `/project/${teamId}`
  const name = encodeURIComponent(item.name)
  switch (item.group) {
    case 'events':
      return `${project}/data-management/events?q=${name}`
    case 'event_properties':
    case 'person_properties':
      return `${project}/data-management/properties?q=${name}`
    case 'actions':
      return `${project}/actions/${item.value}`
    case 'cohorts':
      return `${project}/cohorts/${item.value}`
    case 'flags':
      return `${project}/feature_flags/${item.value}`
    default:
      return null
  }
}

interface EntryCardProps {
  teamId: number
  entry: Entry
  isPinned: boolean
  onPin: () => void
}

/** Explains what is marked in the list. Stands beside the picker, where there is room for it. */
export function EntryCard({ teamId, entry, isPinned, onPin }: EntryCardProps) {
  const card = useRef<HTMLDivElement>(null)
  const [side, setSide] = useState<'right' | 'left' | 'below'>('right')
  useEffect(() => {
    // The popup gets its place a moment after it was drawn.
    const frame = requestAnimationFrame(() => {
      const box = card.current?.parentElement?.getBoundingClientRect()
      if (box) setSide(window.innerWidth - box.right >= WIDTH ? 'right' : box.left >= WIDTH ? 'left' : 'below')
    })
    return () => cancelAnimationFrame(frame)
  }, [])
  const { item, label, about } = entry
  const page = pageOf(teamId, entry)
  const text = about?.description ?? (item.group === 'events' ? describeEvent(item.name) : describeProperty(item.name))
  const examples = item.group.endsWith('_properties') ? examplesOf(item.name) : []
  const raw = String(item.group === 'actions' || item.group === 'cohorts' || item.group === 'flags' ? '' : item.value)
  return (
    <div
      ref={card}
      role="note"
      aria-label={`About ${label}`}
      className={cx(
        'flex flex-col gap-2 bg-raised p-3 text-sm',
        side === 'below'
          ? 'max-h-40 overflow-y-auto border-t border-line'
          : 'absolute top-0 max-h-90 w-72 overflow-y-auto rounded-lg border border-line shadow-popup',
        side === 'right' && 'left-full ml-1',
        side === 'left' && 'right-full mr-1',
      )}
    >
      <div>
        <p className="text-xs text-muted">{TYPES[item.group] ?? 'Property'}</p>
        <p className="flex items-center gap-1 font-semibold wrap-anywhere">
          {label}
          {about?.verified && <BadgeCheck size={14} className="shrink-0 text-success" aria-label="Verified" />}
        </p>
      </div>
      {text && <p className="text-muted">{text}</p>}
      {about?.tags && about.tags.length > 0 && (
        <div className="flex flex-wrap gap-1">
          {about.tags.map((tag) => (
            <Badge key={tag}>{tag}</Badge>
          ))}
        </div>
      )}
      <dl className="flex flex-col gap-1 text-xs">
        {item.propertyType && <Fact name="Type">{item.propertyType}</Fact>}
        {examples.length > 0 && <Fact name="Examples">{examples.join(', ')}</Fact>}
        {about?.createdAt && <Fact name="First seen">{formatRelative(about.createdAt)}</Fact>}
        {about?.lastSeenAt && <Fact name="Last seen">{formatRelative(about.lastSeenAt)}</Fact>}
        {raw !== '' && raw !== label && (
          <Fact name="Sent as">
            <code className="font-mono wrap-anywhere">{raw}</code>
          </Fact>
        )}
      </dl>
      <div className="flex items-center gap-1 border-t border-line pt-2">
        <Button size="sm" variant="ghost" icon={isPinned ? <PinOff size={12} aria-hidden /> : <Pin size={12} aria-hidden />} onClick={onPin}>
          {isPinned ? 'Unpin' : 'Pin'}
        </Button>
        {page !== null && (
          // In a new tab, as what is being edited here would be left.
          <a href={page} target="_blank" rel="noreferrer" className="ml-auto inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs font-medium text-accent hover:underline">
            View or edit
            <ExternalLink size={12} aria-hidden />
          </a>
        )}
      </div>
    </div>
  )
}

function Fact({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="flex gap-2">
      <dt className="w-16 shrink-0 text-muted">{name}</dt>
      <dd className="min-w-0">{children}</dd>
    </div>
  )
}
