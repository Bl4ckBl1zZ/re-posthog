import { Link } from '@tanstack/react-router'
import { AppWindow, BadgeCheck, EyeOff, type LucideIcon, Tag, Zap } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Tooltip } from '@/components/tooltip'
import { describeEvent, eventLabel, propertyLabel } from '@/lib/labels'

import type { Definition, EventDefinition, Kind, PropertyDefinition, PropertyOwner, PropertyType } from './api'

export const TYPES: { value: PropertyType | 'unknown'; label: string }[] = [
  { value: 'unknown', label: 'Not known' },
  { value: 'String', label: 'Text' },
  { value: 'Numeric', label: 'Number' },
  { value: 'Boolean', label: 'True or false' },
  { value: 'DateTime', label: 'Date and time' },
  { value: 'Duration', label: 'Duration in seconds' },
]

/** What people read instead of `$pageview`. */
export const labelOf = (kind: Kind, name: string, owner?: PropertyOwner) =>
  kind === 'event_definitions' ? eventLabel(name) : propertyLabel(name, owner)

function lookOf(kind: Kind, item: Definition): [LucideIcon, string] {
  if (item.verified) return [BadgeCheck, 'Verified']
  if (item.hidden) return [EyeOff, 'Hidden']
  if (item.name.startsWith('$')) return [AppWindow, 'Sent by the library']
  return kind === 'event_definitions' ? [Zap, 'Custom event'] : [Tag, 'Custom property']
}

/** Its state, or who sends it: the library, or the project itself. */
export function DefinitionIcon({ kind, item, size = 16 }: { kind: Kind; item: Definition; size?: number }) {
  const [Icon, text] = lookOf(kind, item)
  return (
    <Tooltip content={text}>
      <span role="img" aria-label={text} className={item.verified ? 'inline-flex text-success' : 'inline-flex text-muted'}>
        <Icon size={size} aria-hidden />
      </span>
    </Tooltip>
  )
}

/** The name in a list, which leads to its page, with what someone wrote about it. */
export function DefinitionName({ kind, item, owner }: { kind: Kind; item: EventDefinition | PropertyDefinition; owner?: PropertyOwner }) {
  const teamId = useTeamId()
  const label = labelOf(kind, item.name, owner)
  const description = item.description || (kind === 'event_definitions' ? describeEvent(item.name) : undefined)
  return (
    <div className="flex min-w-0 flex-col items-start gap-0.5">
      <Link
        to={kind === 'event_definitions' ? '/project/$teamId/data-management/events/$definitionId' : '/project/$teamId/data-management/properties/$definitionId'}
        params={{ teamId, definitionId: item.id }}
        {...(label !== item.name && { title: item.name })}
        className="rounded-sm font-medium wrap-anywhere hover:underline"
      >
        {label}
      </Link>
      {description && <span className="line-clamp-2 text-xs text-muted">{description}</span>}
    </div>
  )
}

export function TagList({ tags }: { tags: readonly string[] }) {
  if (tags.length === 0) return <span className="text-muted">—</span>
  return (
    <span className="flex flex-wrap gap-1">
      {tags.map((tag) => (
        <Badge key={tag}>{tag}</Badge>
      ))}
    </span>
  )
}

export function TypeBadge({ type }: { type: PropertyType | null }) {
  if (type === null) return <span className="text-muted">—</span>
  return (
    <Badge tone="success">
      <span className="uppercase">{type}</span>
    </Badge>
  )
}
