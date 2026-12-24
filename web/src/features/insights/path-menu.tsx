import { ArrowDownRight, ArrowRight, Clock, Copy, Ellipsis, ExternalLink, Flag, FlagOff, Users, X } from 'lucide-react'
import type { ReactNode } from 'react'

import { formatDuration, formatShare, formatValue, type PathsLink, type PathsNode } from '@/charts'
import { IconButton } from '@/components/button'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import type { SeriesNode } from '@/components/series/series'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'

import { type Actors, nodeActors } from './actors'
import { newInsightLink } from './links'
import { defaultQuery, type InsightQuery } from './query'

const nameOf = (id: string) => id.replace(/^\d+_/, '')
/** What the server writes for steps that it put together. */
export const isMixed = (id: string): boolean => nameOf(id) === '...'

/** The most common way to a step: from it back to the start. */
export function wayTo(links: readonly PathsLink[], id: string): string[] {
  const way = [id]
  for (let at = id; ; ) {
    const before = links.filter(({ target, source }) => target === at && !way.includes(source))
    if (before.length === 0) return way.reverse()
    at = before.reduce((most, link) => (link.value > most.value ? link : most)).source
    way.push(at)
  }
}

const isAddress = (name: string) => /^(https?:\/\/|\/)/.test(name)

/** A page, a screen or an event, as a step of a funnel. */
function stepOf(name: string, types: readonly string[]): SeriesNode {
  if (types.includes('$pageview') && isAddress(name)) {
    const key = name.startsWith('/') ? '$pathname' : '$current_url'
    return { kind: 'EventsNode', event: '$pageview', name: '$pageview', custom_name: name, properties: [{ type: 'event', key, operator: 'exact', value: [name] }] }
  }
  if (types.includes('$screen') && !types.includes('custom_event')) {
    return { kind: 'EventsNode', event: '$screen', name: '$screen', custom_name: name, properties: [{ type: 'event', key: '$screen_name', operator: 'exact', value: [name] }] }
  }
  return { kind: 'EventsNode', event: name, name }
}

/** The funnel of a way through paths. */
export function funnelTo(query: InsightQuery, links: readonly PathsLink[], id: string): InsightQuery {
  const types = query.pathsFilter?.includeEventTypes ?? []
  return {
    ...defaultQuery('FunnelsQuery'),
    series: wayTo(links, id).filter((step) => !isMixed(step)).map((step) => stepOf(nameOf(step), types)),
    ...(query.dateRange && { dateRange: query.dateRange }),
    ...(query.properties && { properties: query.properties }),
    ...(query.filterTestAccounts && { filterTestAccounts: true }),
  }
}

interface PathMenuProps {
  teamId: number
  node: PathsNode
  query: InsightQuery
  links: readonly PathsLink[]
  /** Only while somebody edits. */
  onChange?: ((query: InsightQuery) => void) | undefined
  onPick?: ((actors: Actors) => void) | undefined
}

/** Who went on and who stopped at a page or event of paths, and what can be done with it. */
export function PathMenu({ teamId, node, query, links, onChange, onPick }: PathMenuProps) {
  const name = nameOf(node.id)
  const filter = query.pathsFilter ?? {}
  const change = (changes: InsightQuery['pathsFilter']) => onChange?.({ ...query, pathsFilter: { ...filter, ...changes } })
  const goesOn = Math.max(0, node.value - node.ended)
  const off = isMixed(node.id) ? 'Several steps were put together here, so nothing more can be done with them.' : undefined
  const line = (label: string, count: number): ReactNode => (
    <span className="flex flex-1 justify-between gap-4">
      <span>{label}</span>
      <span className="text-muted tabular-nums">
        {formatValue(count)} ({formatShare(node.value > 0 ? count / node.value : 0)})
      </span>
    </span>
  )
  const copy = () =>
    copyText(name).then(
      () => toast.success('Name copied'),
      (error: Error) => toast.error('Could not copy', error.message),
    )
  return (
    <Menu align="end" trigger={<IconButton size="sm" label={`More about ${node.name}`} icon={<Ellipsis size={14} aria-hidden />} disabledReason={off} />}>
      {onPick && (
        <>
          {node.step > 1 && (
            <MenuItem icon={<Users size={14} aria-hidden />} onSelect={() => onPick(nodeActors(query, node, 'all'))}>
              {line('Everyone here', node.value)}
            </MenuItem>
          )}
          {goesOn > 0 && (
            <MenuItem icon={<ArrowRight size={14} aria-hidden className="text-success" />} onSelect={() => onPick(nodeActors(query, node, 'continuing'))}>
              {line('Continuing', goesOn)}
            </MenuItem>
          )}
          {node.ended > 0 && (
            <MenuItem icon={<ArrowDownRight size={14} aria-hidden className="text-danger" />} onSelect={() => onPick(nodeActors(query, node, 'ended'))}>
              {line('Dropping off', node.ended)}
            </MenuItem>
          )}
        </>
      )}
      {node.average !== null && (
        <p className="flex items-center gap-2 px-2 py-1.5 text-muted">
          <Clock size={14} aria-hidden />
          <span className="flex flex-1 justify-between gap-4">
            Average time from previous step <span className="tabular-nums">{formatDuration(node.average / 1000)}</span>
          </span>
        </p>
      )}
      <MenuSeparator />
      {onChange && (
        <>
          <MenuItem icon={<Flag size={14} aria-hidden />} onSelect={() => change({ startPoint: name })}>
            Set as path start
          </MenuItem>
          <MenuItem icon={<FlagOff size={14} aria-hidden />} onSelect={() => change({ endPoint: name })}>
            Set as path end
          </MenuItem>
          <MenuItem icon={<X size={14} aria-hidden />} onSelect={() => change({ excludeEvents: [...new Set([...(filter.excludeEvents ?? []), name])] })}>
            Exclude path item
          </MenuItem>
        </>
      )}
      <MenuItem icon={<ExternalLink size={14} aria-hidden />} onSelect={() => window.open(newInsightLink(teamId, funnelTo(query, links, node.id)), '_blank', 'noopener')}>
        View funnel
      </MenuItem>
      <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={() => void copy()}>
        Copy path item name
      </MenuItem>
    </Menu>
  )
}
