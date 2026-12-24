import { useQuery } from '@tanstack/react-query'
import { Layers } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Combobox } from '@/components/combobox'
import { EmptyState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import type { DateRange } from '@/lib/date-range'
import { formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type AttributeFilter, attributeNamesQuery, type GroupKey, type GroupOrder, groupsQuery, type LogGroup, type LogsFilter } from './api'
import { formatLogTime } from './format'

const FIELDS = [
  { value: 'log:service_name', label: 'Service' },
  { value: 'log:severity_text', label: 'Level' },
  { value: 'log:trace_id', label: 'Trace ID' },
  { value: 'log:event_name', label: 'Event name' },
]
const LIMIT = 500
const keyText = ({ type, key }: GroupKey) => `${type}:${key}`
const nameOf = (group: GroupKey) => FIELDS.find(({ value }) => value === keyText(group))?.label ?? group.key

function GroupPicker({
  value,
  others,
  dateRange,
  label,
  onChange,
}: {
  value: GroupKey | undefined
  others: readonly GroupKey[]
  dateRange: DateRange
  label: string
  onChange: (value: GroupKey | undefined) => void
}) {
  const teamId = useTeamId()
  const [search, setSearch] = useState('')
  const wanted = useSettled(search)
  const logs = useQuery(attributeNamesQuery(teamId, 'logs', 'log', dateRange, wanted))
  const resources = useQuery(attributeNamesQuery(teamId, 'logs', 'resource', dateRange, wanted))
  const taken = new Set(others.map(keyText))
  const options = [
    ...(value && others.length > 0 ? [{ value: 'none', label: 'Nothing else' }] : []),
    ...FIELDS.map((field) => ({ ...field, group: 'Log' })),
    ...(logs.data?.results ?? []).map(({ name }) => ({ value: `log_attribute:${name}`, label: name, group: 'Log attributes' })),
    ...(resources.data?.results ?? []).map(({ name }) => ({ value: `log_resource_attribute:${name}`, label: name, group: 'Resource attributes' })),
  ].filter((option) => !taken.has(option.value))
  return (
    <Combobox
      inline
      aria-label={label}
      placeholder="Pick an attribute"
      searchPlaceholder="Search attributes…"
      options={options}
      value={value ? keyText(value) : null}
      {...(value && { valueLabel: nameOf(value) })}
      onSearch={setSearch}
      loading={logs.isFetching || resources.isFetching}
      onChange={(picked) => {
        if (picked === 'none') return onChange(undefined)
        const at = picked.indexOf(':')
        onChange({ type: picked.slice(0, at) as GroupKey['type'], key: picked.slice(at + 1) })
      }}
    />
  )
}

/** `Group by … and …`: up to three. */
export function GroupBy({ groups, dateRange, onChange }: { groups: GroupKey[]; dateRange: DateRange; onChange: (groups: GroupKey[]) => void }) {
  const places = Math.min(3, groups.length + 1)
  return (
    <span className="flex flex-wrap items-center gap-1.5 text-xs">
      <span className="text-muted">Group by</span>
      {Array.from({ length: places }, (_, index) => (
        <span key={index} className="flex items-center gap-1.5">
          {index > 0 && <span className="text-muted">and</span>}
          <GroupPicker
            label={index === 0 ? 'Group by' : `Group by, number ${index + 1}`}
            value={groups[index]}
            others={groups.filter((_one, at) => at !== index)}
            dateRange={dateRange}
            onChange={(picked) =>
              onChange(
                picked === undefined
                  ? groups.filter((_one, at) => at !== index)
                  : index < groups.length
                    ? groups.map((one, at) => (at === index ? picked : one))
                    : [...groups, picked],
              )
            }
          />
        </span>
      ))}
    </span>
  )
}

/** What a group stands for, as filters for the list. Service and level have a place of their own. */
export function filtersOf(groups: readonly GroupKey[], values: readonly string[]): AttributeFilter[] {
  return groups.map(({ key, type }, index) => {
    const value = values[index] ?? ''
    return value === '' ? { key, type, operator: 'is_not_set' } : { key, type, operator: 'exact', value: [value] }
  })
}

const isOrder = (column: string): column is GroupOrder => ['log_count', 'error_count', 'last_seen'].includes(column)

export function Groups({
  filter,
  groups,
  timeZone,
  onOpen,
}: {
  filter: LogsFilter
  groups: GroupKey[]
  timeZone: string
  onOpen: (values: string[]) => void
}) {
  const teamId = useTeamId()
  const [sort, setSort] = useState<{ by: GroupOrder; descending: boolean }>({ by: 'log_count', descending: true })
  const found = useQuery(groupsQuery(teamId, filter, groups, sort, LIMIT))
  if (groups.length === 0) {
    return (
      <EmptyState icon={<Layers size={20} aria-hidden />} title="Pick an attribute to group by">
        Logs with the same value are counted together.
      </EmptyState>
    )
  }
  const columns: Column<LogGroup>[] = [
    ...groups.map((group, index): Column<LogGroup> => ({
      id: keyText(group),
      header: nameOf(group),
      width: '20rem',
      cell: ({ values }) => {
        const text = values.map((value) => value || '(empty)').join(', ')
        const own = values[index] || <span className="text-muted italic">(empty)</span>
        if (index > 0) return own
        return (
          <button type="button" aria-label={`Show the logs of ${text}`} onClick={() => onOpen(values)} className="max-w-full truncate rounded-sm text-accent hover:underline">
            {own}
          </button>
        )
      },
    })),
    { id: 'log_count', header: 'Logs', align: 'right', width: '7rem', sortValue: (one) => one.log_count, cell: (one) => formatNumber(one.log_count) },
    {
      id: 'error_count',
      header: 'Errors',
      align: 'right',
      width: '7rem',
      sortValue: (one) => one.error_count,
      cell: (one) => <span className={one.error_count > 0 ? 'text-danger' : 'text-muted'}>{formatNumber(one.error_count)}</span>,
    },
    { id: 'last_seen', header: 'Last seen', width: '13rem', sortValue: (one) => one.last_seen, cell: (one) => formatLogTime(one.last_seen, timeZone) },
  ]
  const shown: Sort = { column: sort.by, descending: sort.descending }
  const data = found.data
  return (
    <div className="flex min-h-0 flex-1 flex-col max-md:h-[70dvh]">
      <div className="min-h-0 flex-1">
        <DataTable
          label="Groups"
          columns={columns}
          rows={data?.results}
          rowKey={({ values }) => JSON.stringify(values)}
          height="100%"
          sort={shown}
          onSortChange={({ column, descending }) => isOrder(column) && setSort({ by: column, descending })}
          error={found.error}
          onRetry={() => void found.refetch()}
          empty={<EmptyState title="No logs found">Choose a longer time or fewer filters.</EmptyState>}
        />
      </div>
      {data && data.results.length < data.group_count && (
        <p className="px-3 py-2 text-xs text-muted">
          Top {formatNumber(data.results.length)} of {formatNumber(data.group_count)} groups (based on {formatNumber(data.log_count)} logs)
        </p>
      )}
    </div>
  )
}
