import { Ellipsis, Plus, Settings2, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Popover } from '@/components/popover'
import { useCohortChoices, usePropertyDefinitions } from '@/components/property-filter/api'
import { type Breakdown, type BreakdownFilter, breakdownsOf, type BreakdownType, cohortsOf, DEFAULT_LIMIT, withBreakdowns, withCohorts } from '@/components/series/breakdown'
import { Switch } from '@/components/switch'
import { type TaxonomicGroup, type TaxonomicItem, TaxonomicPicker } from '@/components/taxonomic-picker'
import { propertyLabel } from '@/lib/labels'

import { NumberBox, Setting } from './parts'
import { type InsightQuery, isInsightQuery, without } from './query'

const GROUPS: TaxonomicGroup[] = ['event_properties', 'person_properties', 'group_properties', 'session_properties', 'feature_flags', 'event_metadata', 'elements', 'sql']

/** The server splits by the text, address and tag of an element, but not by its selector. */
export const canBreakDown = ({ group, value }: TaxonomicItem) => group !== 'elements' || value !== 'selector'

/** What a picked entry is as a breakdown. */
export function toBreakdown({ group, value, groupTypeIndex }: TaxonomicItem): Breakdown | null {
  const property = String(value)
  const of = (type: BreakdownType): Breakdown => ({ property, type })
  switch (group) {
    case 'event_properties':
      return of('event')
    case 'person_properties':
      return of('person')
    case 'group_properties':
      return { ...of('group'), group_type_index: groupTypeIndex ?? 0 }
    case 'session_properties':
      return of('session')
    case 'feature_flags':
      // Events carry the value that a flag had.
      return { property: property.startsWith('$feature/') ? property : `$feature/${property}`, type: 'event' }
    case 'event_metadata':
      return of('event_metadata')
    case 'elements':
      return of('element')
    case 'sql':
      return of('hogql')
    default:
      return null
  }
}

const GROUP_OF: Record<string, TaxonomicGroup> = {
  event: 'event_properties',
  person: 'person_properties',
  group: 'group_properties',
  session: 'session_properties',
  event_metadata: 'event_metadata',
  element: 'elements',
  hogql: 'sql',
}

const nameOf = ({ property, type }: Breakdown) => (type === 'hogql' ? property : propertyLabel(property, type))
const isSame = (a: Breakdown, b: Breakdown) => a.property === b.property && a.type === b.type && a.group_type_index === b.group_type_index

/** In a few words, for the folded part of the editor. */
export function describeBreakdown(filter: BreakdownFilter | null | undefined): string | undefined {
  if (!filter) return undefined
  const cohorts = cohortsOf(filter)
  if (cohorts.length > 0) return cohorts.length === 1 ? '1 cohort' : `${cohorts.length} cohorts`
  return breakdownsOf(filter).map(nameOf).join(', ') || undefined
}

interface BreakdownEditorProps {
  teamId: number
  query: InsightQuery
  onChange: (query: InsightQuery) => void
  /** Of the insight, so that only their properties are offered first. */
  eventNames: string[]
}

const NONE: BreakdownFilter = {}

/** Splits a result by properties, SQL or cohorts. A click on one of them has its settings. */
export function BreakdownEditor({ teamId, query, onChange, eventNames }: BreakdownEditorProps) {
  const filter = query.breakdownFilter ?? NONE
  const max = query.kind === 'TrendsQuery' ? 3 : 1
  const change = (next: BreakdownFilter) => onChange(without({ ...query, breakdownFilter: Object.keys(next).length > 0 ? next : undefined }))
  const items = breakdownsOf(filter)
  const cohorts = cohortsOf(filter)
  const names = useCohortChoices(teamId, '', cohorts.length > 0)
  const setItems = (next: Breakdown[]) => change(withBreakdowns(filter, next, max === 1))
  const hasRoom = cohorts.length > 0 || items.length < max
  // Cohorts and properties cannot be mixed.
  const properties = query.kind === 'RetentionQuery' ? GROUPS.slice(0, 2) : GROUPS
  const groups: TaxonomicGroup[] = cohorts.length > 0 ? ['cohorts'] : items.length > 0 ? properties : [...properties, 'cohorts']
  const add = (item: TaxonomicItem) => {
    if (item.group === 'cohorts') {
      if (!cohorts.map(String).includes(String(item.value))) change(withCohorts(filter, [...cohorts, item.value]))
      return
    }
    const next = toBreakdown(item)
    if (next && !items.some((other) => isSame(other, next))) setItems([...items, next])
  }
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-2">
      {items.map((item, index) => (
        <span key={index} role="group" aria-label={`By ${nameOf(item)}`} className="flex max-w-full items-center rounded-md border border-control bg-surface">
          <BreakdownMenu
            teamId={teamId}
            item={item}
            groups={properties}
            eventNames={eventNames}
            canCleanPaths={query.kind === 'TrendsQuery' || query.kind === 'FunnelsQuery'}
            filter={filter}
            onChange={(next) => setItems(items.with(index, next))}
            onFilter={change}
          />
          <IconButton size="sm" label={`Remove breakdown by ${nameOf(item)}`} icon={<X size={12} aria-hidden />} onClick={() => setItems(items.toSpliced(index, 1))} />
        </span>
      ))}
      {cohorts.map((id) => {
        const name = id === 'all' ? 'All users' : (names.data?.find((cohort) => cohort.id === Number(id))?.name ?? `Cohort ${id}`)
        return (
          <span key={id} role="group" aria-label={`By ${name}`} className="flex h-7 max-w-full items-center rounded-md border border-control pl-2 text-xs">
            <span className="truncate">{name}</span>
            <IconButton size="sm" label={`Remove breakdown by ${name}`} icon={<X size={12} aria-hidden />} onClick={() => change(withCohorts(filter, cohorts.filter((other) => other !== id)))} />
          </span>
        )
      })}
      {hasRoom && (
        <TaxonomicPicker
          groups={groups}
          eventNames={eventNames}
          accept={canBreakDown}
          placeholder={cohorts.length > 0 ? 'Find a cohort' : 'Find a property'}
          onPick={add}
          trigger={
            <Button size="sm" icon={<Plus size={14} aria-hidden />}>
              {cohorts.length > 0 ? 'Add cohort' : 'Add breakdown'}
            </Button>
          }
        />
      )}
      {items.length + cohorts.length > 0 && <AllBreakdowns filter={filter} onChange={change} hasLimit={cohorts.length === 0} canHideOther={query.kind === 'TrendsQuery'} />}
    </div>
  )
}

interface AllBreakdownsProps {
  filter: BreakdownFilter
  onChange: (filter: BreakdownFilter) => void
  hasLimit: boolean
  canHideOther: boolean
}

/** What belongs to all breakdowns together. */
function AllBreakdowns({ filter, onChange, hasLimit, canHideOther }: AllBreakdownsProps) {
  if (!hasLimit) return null
  return (
    <Popover label="Options of the breakdown" align="end" trigger={<IconButton size="sm" label="Options of the breakdown" icon={<Ellipsis size={14} aria-hidden />} />}>
      <div className="flex w-72 flex-col gap-3 p-3">
        <Setting label="Breakdown limit">
          <NumberBox label="Breakdown limit" min={1} max={1000} value={filter.breakdown_limit ?? DEFAULT_LIMIT} onChange={(limit = DEFAULT_LIMIT) => onChange({ ...filter, breakdown_limit: limit })} />
        </Setting>
        {canHideOther && (
          <Switch
            label="Group remaining values under “Other”"
            hint="Otherwise values beyond the limit are left out."
            checked={filter.breakdown_hide_other_aggregation !== true}
            onChange={(on) => onChange(without({ ...filter, breakdown_hide_other_aggregation: on ? undefined : true }) as BreakdownFilter)}
          />
        )}
      </div>
    </Popover>
  )
}

/** Properties that hold an address. */
const isAddress = (name: string) => /url|pathname|referrer$/i.test(name)
const USUAL_BINS = 10

interface BreakdownMenuProps {
  teamId: number
  item: Breakdown
  groups: TaxonomicGroup[]
  eventNames: string[]
  canCleanPaths: boolean
  filter: BreakdownFilter
  onChange: (item: Breakdown) => void
  onFilter: (filter: BreakdownFilter) => void
}

function BreakdownMenu({ teamId, item, groups, eventNames, canCleanPaths, filter, onChange, onFilter }: BreakdownMenuProps) {
  const [open, setOpen] = useState(false)
  const { property, type, group_type_index: group } = item
  const owner = type === 'person' || type === 'session' || type === 'group' ? type : 'event'
  const isSimple = ['event', 'person', 'session', 'group'].includes(type)
  const definitions = usePropertyDefinitions(teamId, owner, property, group ?? null, open && isSimple)
  const isNumber = type === 'session' ? property.endsWith('duration') : definitions.data?.find(({ name }) => name === property)?.property_type === 'Numeric'
  const bins = item.histogram_bin_count
  const { histogram_bin_count: _bins, normalize_url: _normalize, ...plain } = item
  const name = nameOf(item)
  return (
    <Popover
      label={`Breakdown by ${name}`}
      open={open}
      onOpenChange={setOpen}
      trigger={
        <Button size="sm" variant="ghost" icon={<Settings2 size={12} aria-hidden />} aria-label={`Settings of the breakdown by ${name}`}>
          <span className="max-w-56 truncate text-text">{name}</span>
        </Button>
      }
    >
      <div className="flex w-72 flex-col gap-3 p-3">
        <TaxonomicPicker
          groups={groups}
          eventNames={eventNames}
          accept={canBreakDown}
          value={{ group: GROUP_OF[type] ?? 'event_properties', name, value: property, ...(group !== undefined && { groupTypeIndex: group }) }}
          onPick={(picked) => {
            const next = toBreakdown(picked)
            if (next) onChange(next)
            setOpen(false)
          }}
          trigger={<Button size="sm">Choose another property</Button>}
        />
        {(isNumber || bins !== undefined) && (
          <>
            <Switch label="Group numeric values into bins" checked={bins !== undefined} onChange={(on) => onChange({ ...plain, ...(on && { histogram_bin_count: USUAL_BINS }) })} />
            {bins !== undefined && (
              <Setting label="Bins">
                <NumberBox label="Number of bins" min={1} max={400} value={bins} onChange={(count = USUAL_BINS) => onChange({ ...plain, histogram_bin_count: count })} />
              </Setting>
            )}
          </>
        )}
        {(isAddress(property) || item.normalize_url === true) && (
          <Switch
            label="Normalize paths"
            hint="Ignores a slash at the end, so /a and /a/ are one."
            checked={item.normalize_url === true}
            onChange={(on) => onChange({ ...plain, ...(bins !== undefined && { histogram_bin_count: bins }), ...(on && { normalize_url: true }) })}
          />
        )}
        {canCleanPaths && (isAddress(property) || filter.breakdown_path_cleaning === true) && (
          <Switch
            label="Path cleaning"
            hint="Applies the rules of the project for addresses."
            checked={filter.breakdown_path_cleaning === true}
            onChange={(on) => onFilter(without({ ...filter, breakdown_path_cleaning: on || undefined }) as BreakdownFilter)}
          />
        )}
      </div>
    </Popover>
  )
}

/** Raises the limit of a breakdown that has more values than are shown. */
export function MoreValues({ query, hasMore, onChange }: { query: InsightQuery; hasMore: boolean; onChange: ((query: InsightQuery) => void) | undefined }) {
  if (!hasMore || !isInsightQuery(query) || !query.breakdownFilter) return null
  const limit = query.breakdownFilter.breakdown_limit ?? DEFAULT_LIMIT
  const next = STEPS.find((step) => step > limit)
  return (
    <p className="flex flex-wrap items-center gap-2 px-4 pb-3 text-muted">
      This breakdown has more values than are shown: the limit is {limit}.
      {onChange && next !== undefined && (
        <Button size="sm" onClick={() => onChange({ ...query, breakdownFilter: { ...query.breakdownFilter, breakdown_limit: next } })}>
          Set to {next}
        </Button>
      )}
    </p>
  )
}
const STEPS = [25, 50, 100, 250, 500, 1000]
