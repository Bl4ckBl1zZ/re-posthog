import { Copy, Plus, Trash2 } from 'lucide-react'

import { Button, IconButton } from '@/components/button'
import { FilterBar } from '@/components/filter-bar'
import { describeFilter, type PropertyFilter } from '@/components/property-filter/filter'
import { type FilterGroup, type FilterGroups, isGroup } from '@/components/property-filter/groups'
import { Select } from '@/components/select'
import type { TaxonomicGroup } from '@/components/taxonomic-picker'
import { propertyLabel } from '@/lib/labels'

const SOURCES: TaxonomicGroup[] = ['event_properties', 'person_properties', 'group_properties', 'session_properties', 'cohorts', 'feature_flags', 'elements', 'event_metadata', 'page_urls', 'screens', 'sql']
const JOINS = [
  { value: 'AND', label: 'all' },
  { value: 'OR', label: 'any' },
] as const

const describe = (group: FilterGroup): string => group.values.map((value) => (isGroup(value) ? `(${describe(value)})` : describeFilter(value))).join(` ${group.type.toLowerCase()} `)

/** In a few words, for the folded part of the editor. */
export function describeGroups({ values }: FilterGroups): string | undefined {
  const filters = values.flatMap((group) => group.values).filter((value): value is PropertyFilter => !isGroup(value))
  if (filters.length === 0) return undefined
  const names = filters.slice(0, 2).map((filter) => (filter.type === 'cohort' ? (filter.cohort_name ?? 'cohort') : propertyLabel(filter.key, filter.type)))
  return filters.length > 2 ? `${names.join(', ')} and ${filters.length - 2} more` : names.join(', ')
}

interface GroupsProps {
  groups: FilterGroups
  onChange: (groups: FilterGroups) => void
  eventNames: string[]
}

/** Conditions for the whole insight as chips, in groups that are joined with "all" or "any". */
export function InsightFilters({ groups, onChange, eventNames }: GroupsProps) {
  const { values } = groups
  const replace = (index: number, group: FilterGroup) => onChange({ ...groups, values: values.with(index, group) })
  return (
    <div className="flex min-w-0 flex-col items-start gap-2">
      {values.length > 1 && (
        <div className="flex items-center gap-2 text-muted">
          Match
          <Select inline aria-label="Match which groups" options={JOINS} value={groups.type} onChange={(type) => onChange({ ...groups, type })} />
          of these groups
        </div>
      )}
      {values.map((group, index) => {
        const filters = group.values.filter((value): value is PropertyFilter => !isGroup(value))
        const nested = group.values.filter(isGroup)
        return (
          <div key={index} role="group" aria-label={`Filter group ${index + 1}`} className="flex w-full min-w-0 flex-col gap-2">
            {index > 0 && <span className="text-xs text-muted">{groups.type.toLowerCase()}</span>}
            <div className="flex w-full min-w-0 items-start gap-1 rounded-md border border-line p-2">
              <div className="flex min-w-0 flex-1 flex-col gap-2">
                <FilterBar
                  groups={SOURCES}
                  filters={filters}
                  eventNames={eventNames}
                  match={group.type}
                  onMatch={(type) => replace(index, { ...group, type })}
                  onChange={(next) => replace(index, { ...group, values: [...next, ...nested] })}
                />
                {/* Older insights can have groups in groups. They are kept, and can be read. */}
                {nested.map((inner, position) => (
                  <p key={position} className="rounded-md bg-sunken px-2.5 py-1.5 font-mono text-xs wrap-anywhere">
                    {describe(inner)}
                  </p>
                ))}
              </div>
              <IconButton label={`Duplicate group ${index + 1}`} size="sm" icon={<Copy size={14} aria-hidden />} onClick={() => onChange({ ...groups, values: values.toSpliced(index, 0, group) })} />
              <IconButton label={`Remove group ${index + 1}`} size="sm" icon={<Trash2 size={14} aria-hidden />} onClick={() => onChange({ ...groups, values: values.toSpliced(index, 1) })} />
            </div>
          </div>
        )
      })}
      <Button size="sm" icon={<Plus size={14} aria-hidden />} onClick={() => onChange({ ...groups, values: [...values, { type: 'AND', values: [] }] })}>
        Add filter group
      </Button>
    </div>
  )
}
