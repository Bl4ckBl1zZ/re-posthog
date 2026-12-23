import { Copy, Plus, Trash2 } from 'lucide-react'

import { Button, IconButton } from '../button'
import { Select } from '../select'
import { describeFilter, type FilterType, type PropertyFilter } from './filter'
import { type FilterGroup, type FilterGroups, isGroup } from './groups'
import { PropertyFilterEditor } from './index'

const JOINS = [
  { value: 'AND', label: 'all' },
  { value: 'OR', label: 'any' },
] as const

interface GroupsEditorProps {
  teamId: number
  groups: FilterGroups
  onChange: (groups: FilterGroups) => void
  types?: readonly FilterType[]
}

const describe = (group: FilterGroup): string =>
  group.values
    .map((value) => (isGroup(value) ? `(${describe(value)})` : describeFilter(value)))
    .join(` ${group.type.toLowerCase()} `)

/** Edits groups of conditions, joined with AND or OR. Send `completeGroups(groups)`. */
export function FilterGroupsEditor({ teamId, groups, onChange, types }: GroupsEditorProps) {
  const { values } = groups
  const replace = (index: number, group: FilterGroup) => onChange({ ...groups, values: values.with(index, group) })
  return (
    <div className="flex min-w-0 flex-col items-start gap-2">
      {values.length > 1 && (
        <div className="flex items-center gap-2 text-muted">
          <span>Match</span>
          <Select
            inline
            aria-label="Match which groups"
            options={JOINS}
            value={groups.type}
            onChange={(type) => onChange({ ...groups, type })}
          />
          <span>of these groups</span>
        </div>
      )}
      {values.map((group, index) => {
        const filters = group.values.filter((value): value is PropertyFilter => !isGroup(value))
        const nested = group.values.filter(isGroup)
        return (
          <div key={index} role="group" aria-label={`Filter group ${index + 1}`} className="flex w-full flex-col gap-2">
            {index > 0 && <span className="text-xs text-muted">{groups.type.toLowerCase()}</span>}
            <div className="flex w-full flex-col gap-2 rounded-md border border-line p-3">
              <div className="flex items-center gap-2 text-muted">
                <Select
                  inline
                  aria-label={`Match which conditions of group ${index + 1}`}
                  options={JOINS}
                  value={group.type}
                  onChange={(type) => replace(index, { ...group, type })}
                />
                <span className="flex-1">of these are true</span>
                <IconButton
                  label={`Duplicate group ${index + 1}`}
                  size="sm"
                  icon={<Copy size={14} aria-hidden />}
                  onClick={() => onChange({ ...groups, values: values.toSpliced(index, 0, group) })}
                />
                <IconButton
                  label={`Remove group ${index + 1}`}
                  size="sm"
                  icon={<Trash2 size={14} aria-hidden />}
                  onClick={() => onChange({ ...groups, values: values.toSpliced(index, 1) })}
                />
              </div>
              <PropertyFilterEditor
                teamId={teamId}
                filters={filters}
                join={group.type}
                {...(types && { types })}
                onChange={(next) => replace(index, { ...group, values: [...next, ...nested] })}
              />
              {/* Older insights can have groups in groups. They are kept, and can be read. */}
              {nested.map((inner, position) => (
                <p key={position} className="rounded-md bg-sunken px-2.5 py-1.5 font-mono text-xs wrap-anywhere">
                  {describe(inner)}
                </p>
              ))}
            </div>
          </div>
        )
      })}
      <Button
        size="sm"
        variant="ghost"
        icon={<Plus size={14} aria-hidden />}
        onClick={() => onChange({ ...groups, values: [...values, { type: 'AND', values: [] }] })}
      >
        Add filter group
      </Button>
    </div>
  )
}
