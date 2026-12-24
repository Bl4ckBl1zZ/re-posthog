import { Menu as Base } from '@base-ui/react/menu'
import { useNavigate } from '@tanstack/react-router'
import { CirclePlay, Database, ListFilter, ListX, Users } from 'lucide-react'
import { useState } from 'react'

import type { QueryNode } from '@/api/query'
import { useTeamId } from '@/app/session'
import { MenuItem, MenuSeparator } from '@/components/menu'
import { POPUP, POPUP_GROUP_LABEL } from '@/components/popup'
import type { PropertyFilter } from '@/components/property-filter'
import { breakdownsOf } from '@/components/series/breakdown'
import type { Actors } from '@/features/insights/actors'
import { newInsightLink } from '@/features/insights/links'
import { type InsightQuery, isInsightQuery, sourceOf } from '@/features/insights/query'
import { cx } from '@/lib/cx'
import { stringifySearch } from '@/lib/search'

import type { DashboardFilters } from './api'
import { conditionsOf } from './insight-info'

/** One result that the whole dashboard is filtered by. It is in the address, and never saved. */
export interface ResultFilter {
  /** The tile it was picked in, which stays as it is. */
  tile: number
  title: string
  properties: PropertyFilter[]
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)
export const isResultFilter = (value: unknown): value is ResultFilter =>
  isObject(value) &&
  typeof value.tile === 'number' &&
  typeof value.title === 'string' &&
  Array.isArray(value.properties) &&
  value.properties.every((item) => isObject(item) && typeof item.key === 'string' && typeof item.type === 'string')

const NOTHING = '$$_posthog_breakdown_null_$$'
/** Everything that is not in one of the values shown by itself. No event has it, so no filter can ask for it. */
const isRest = (value: unknown) => typeof value === 'string' && value !== NOTHING && value.startsWith('$$_posthog_breakdown_')

/** The conditions that stand for a result: the value of each property that it was broken down by. */
export function propertiesOf({ source }: Actors): PropertyFilter[] {
  const query = source.source as QueryNode | undefined
  if (!isInsightQuery(query)) return []
  const chosen = source.breakdown ?? source.funnelStepBreakdown
  const breakdowns = breakdownsOf(query.breakdownFilter ?? {})
  const values = Array.isArray(chosen) ? (chosen as unknown[]) : [chosen]
  if (chosen === undefined || breakdowns.length !== values.length || values.some(isRest)) return []
  const found = breakdowns.flatMap(({ property, type, group_type_index, histogram_bin_count, normalize_url }, index): PropertyFilter[] => {
    const value = values[index] as string | number
    // A range of numbers and a cleaned address are not what the events have.
    if (!['event', 'person', 'session', 'group'].includes(type) || histogram_bin_count || normalize_url) return []
    const condition = value === '' || value === NOTHING ? { operator: 'is_not_set' } : { operator: 'exact', value: [String(value)] }
    return [{ type, key: String(property), ...condition, ...(group_type_index != null && { group_type_index }) } as unknown as PropertyFilter]
  })
  // A part of them would be another result.
  return found.length === breakdowns.length ? found : []
}

/** The recordings around a result: its events, conditions and day. */
export function recordingsSearch({ source }: Actors, filters: DashboardFilters | undefined): Record<string, unknown> | null {
  const query = source.source as QueryNode | undefined
  if (!isInsightQuery(query)) return null
  const series = query.series ?? []
  const node = typeof source.series === 'number' ? series[source.series] : typeof source.funnelStep === 'number' ? series[Math.abs(source.funnelStep) - 1] : series[0]
  const event = node?.kind === 'EventsNode' && typeof node.event === 'string' ? node.event : undefined
  const day = typeof source.day === 'string' ? source.day.slice(0, 10) : undefined
  const range = filters?.date_from ? filters : (query as InsightQuery).dateRange
  const properties = [...conditionsOf(query.properties), ...conditionsOf(filters?.properties), ...propertiesOf({ title: '', source })]
  return {
    ...(event !== undefined && { events: [event] }),
    ...(properties.length > 0 && { properties }),
    ...(day !== undefined ? { from: day, to: day } : { ...(range?.date_from && { from: range.date_from }), ...(range?.date_to && { to: range.date_to }) }),
  }
}

interface ResultMenuProps {
  at: { x: number; y: number }
  /** `null` where no result is under the mouse. */
  actors: Actors | null
  query: QueryNode
  filters: DashboardFilters | undefined
  /** The filter that is on, if it came from this tile. */
  isFiltered: boolean
  onFilter: ((filter: Omit<ResultFilter, 'tile'> | null) => void) | undefined
  onPeople: (actors: Actors) => void
  onClose: () => void
}

/** What can be done with one result, at the place of the mouse. */
export function ResultMenu({ at, actors, query, filters, isFiltered, onFilter, onPeople, onClose }: ResultMenuProps) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [open, setOpen] = useState(true)
  const [anchor] = useState(() => ({ getBoundingClientRect: () => new DOMRect(at.x, at.y, 0, 0) }))
  const properties = actors ? propertiesOf(actors) : []
  const recordings = actors && recordingsSearch(actors, filters)
  const source = sourceOf(query)
  return (
    <Base.Root open={open} onOpenChange={setOpen} onOpenChangeComplete={(isOpen) => !isOpen && onClose()}>
      <Base.Portal>
        <Base.Positioner anchor={anchor} align="start" side="bottom" className="z-50">
          <Base.Popup aria-label="This result" className={cx(POPUP, 'max-h-(--available-height) min-w-48 max-w-80 overflow-y-auto p-1')}>
            {actors && (
              <>
                <p className={cx(POPUP_GROUP_LABEL, 'truncate')}>{actors.title}</p>
                {onFilter &&
                  (isFiltered ? (
                    <MenuItem icon={<ListX size={14} aria-hidden />} onSelect={() => onFilter(null)}>
                      Remove filter
                    </MenuItem>
                  ) : (
                    <MenuItem
                      icon={<ListFilter size={14} aria-hidden />}
                      disabledReason={properties.length === 0 ? 'Only values of a breakdown by a property can filter the others.' : undefined}
                      onSelect={() => onFilter({ title: actors.title, properties })}
                    >
                      Filter dashboard by this result
                    </MenuItem>
                  ))}
                <MenuItem icon={<Users size={14} aria-hidden />} onSelect={() => onPeople(actors)}>
                  View people
                </MenuItem>
                {recordings && (
                  <MenuItem icon={<CirclePlay size={14} aria-hidden />} onSelect={() => void navigate({ href: `/project/${teamId}/replay${stringifySearch(recordings)}` })}>
                    View recordings
                  </MenuItem>
                )}
              </>
            )}
            {source.kind === 'HogQLQuery' && (
              <>
                {actors && <MenuSeparator />}
                <MenuItem icon={<Database size={14} aria-hidden />} onSelect={() => void navigate({ href: newInsightLink(teamId, query) })}>
                  Open in SQL editor
                </MenuItem>
              </>
            )}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}
