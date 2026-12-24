import { useQuery } from '@tanstack/react-query'
import { ChevronDown, ChevronRight, Minus, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { Skeleton } from '@/components/states'
import { cx } from '@/lib/cx'
import { formatCompact, formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type AttributeFilter, attributeNamesQuery, facetQuery, type FacetValue, type FilterType, type Level, LEVELS, type LogsFilter } from './api'
import { type Choice, choiceOf, cycle } from './filter-list'
import type { LogsSearch } from './search'
import { isFlag, isTexts, useStored } from './stored'
import { COLOURS } from './volume-chart'

/** One list of values. Those of attributes have names that differ from sender to sender. */
interface Facet {
  id: string
  label: string
  /** The first of these that logs have. */
  resource?: readonly string[]
  /** An attribute that somebody added. */
  own?: { type: 'log_attribute' | 'log_resource_attribute'; key: string }
}

const GROUPS: { label: string; facets: Facet[] }[] = [
  {
    label: 'Standard',
    facets: [
      { id: 'level', label: 'Level' },
      { id: 'service', label: 'Service' },
      { id: 'environment', label: 'Environment', resource: ['deployment.environment.name', 'deployment.environment', 'env'] },
    ],
  },
  {
    label: 'Kubernetes',
    facets: [
      { id: 'namespace', label: 'Namespace', resource: ['k8s.namespace.name'] },
      { id: 'deployment', label: 'Deployment', resource: ['k8s.deployment.name'] },
      { id: 'pod', label: 'Pod', resource: ['k8s.pod.name'] },
      { id: 'node', label: 'Node', resource: ['k8s.node.name'] },
    ],
  },
  { label: 'Infrastructure', facets: [{ id: 'host', label: 'Host', resource: ['host.name'] }] },
]
const RESOURCES = GROUPS.flatMap(({ facets }) => facets.flatMap(({ resource = [] }) => resource))
const NONE: string[] = []

const toOwn = (text: string): Facet => {
  const at = text.indexOf(':')
  const type = text.slice(0, at) === 'log_resource_attribute' ? 'log_resource_attribute' : 'log_attribute'
  const key = text.slice(at + 1)
  return { id: text, label: key, own: { type, key } }
}

/** What logs have, with counts. One click asks for a value, the next leaves it out, the third takes that back. */
export function FacetRail({
  filter,
  search,
  onChange,
}: {
  filter: LogsFilter
  search: LogsSearch
  onChange: (next: Partial<LogsSearch>) => void
}) {
  const teamId = useTeamId()
  const [find, setFind] = useState('')
  const [added, setAdded] = useStored('facets', NONE, isTexts)
  const { dateRange } = filter
  // Which of the usual resource attributes are there at all.
  const present = useQuery(attributeNamesQuery(teamId, 'logs', 'resource', dateRange, '', RESOURCES))
  const names = new Set(present.data?.results.map(({ name }) => name))
  const groups = [
    ...GROUPS.map(({ label, facets }) => ({
      label,
      facets: facets.flatMap((facet): Facet[] => {
        if (!facet.resource) return [facet]
        const key = facet.resource.find((name) => names.has(name))
        return key === undefined ? [] : [{ ...facet, own: { type: 'log_resource_attribute', key } }]
      }),
    })),
    { label: 'Custom', facets: added.map(toOwn) },
  ]
  const wanted = find.trim().toLowerCase()
  const shown = groups
    .map((group) => ({ ...group, facets: group.facets.filter(({ label, own }) => `${label} ${own?.key ?? ''}`.toLowerCase().includes(wanted)) }))
    .filter(({ facets }) => facets.length > 0)
  return (
    <div className="flex min-h-0 flex-col gap-2">
      <div className="flex items-center gap-1">
        <div className="min-w-0 flex-1">
          <Input type="search" aria-label="Search facets" placeholder="Search facets…" value={find} onValueChange={setFind} />
        </div>
        <AddFacet
          filter={filter}
          onAdd={(facet) => {
            if (!added.includes(facet)) setAdded([...added, facet])
          }}
        />
      </div>
      {shown.length === 0 && <p className="px-2 py-3 text-muted">No matching facets</p>}
      {shown.map((group) => (
        <div key={group.label} role="group" aria-label={group.label}>
          <h3 className="px-1 pt-1 text-xs font-medium text-muted">{group.label}</h3>
          {group.facets.map((facet) => (
            <FacetSection
              key={facet.id}
              facet={facet}
              filter={filter}
              search={search}
              onChange={onChange}
              {...(group.label === 'Custom' && { onRemove: () => setAdded(added.filter((id) => id !== facet.id)) })}
            />
          ))}
        </div>
      ))}
    </div>
  )
}

function AddFacet({ filter, onAdd }: { filter: LogsFilter; onAdd: (facet: string) => void }) {
  const teamId = useTeamId()
  const [open, setOpen] = useState(false)
  const [search, setSearch] = useState('')
  const settled = useSettled(search)
  const own = useQuery({ ...attributeNamesQuery(teamId, 'logs', 'log', filter.dateRange, settled), enabled: open })
  const resource = useQuery({ ...attributeNamesQuery(teamId, 'logs', 'resource', filter.dateRange, settled), enabled: open })
  const toOptions = (names: { name: string; propertyFilterType: FilterType }[] | undefined, group: string) =>
    (names ?? []).map(({ name, propertyFilterType }) => ({ value: `${propertyFilterType}:${name}`, label: name, group }))
  return (
    <Popover
      label="Add custom facet"
      open={open}
      onOpenChange={setOpen}
      align="end"
      trigger={<IconButton label="Add custom facet" icon={<Plus size={14} aria-hidden />} />}
    >
      <div className="w-72 p-3">
        <Combobox
          aria-label="Attribute as facet"
          placeholder="Pick an attribute"
          options={[...toOptions(own.data?.results, 'Attributes'), ...toOptions(resource.data?.results, 'Resource attributes')]}
          value={null}
          onChange={(facet) => {
            onAdd(facet)
            setOpen(false)
          }}
          onSearch={setSearch}
          loading={own.isFetching || resource.isFetching}
          empty="No attribute in this time has this name."
        />
      </div>
    </Popover>
  )
}

/** The key and type of the filter that a facet sets, if it is not one of the lists of the address. */
const filterOf = ({ id, own }: Facet): { key: string; type: FilterType } =>
  own ?? (id === 'level' ? { key: 'severity_text', type: 'log' } : { key: 'service_name', type: 'log' })

function FacetSection({
  facet,
  filter,
  search,
  onChange,
  onRemove,
}: {
  facet: Facet
  filter: LogsFilter
  search: LogsSearch
  onChange: (next: Partial<LogsSearch>) => void
  onRemove?: () => void
}) {
  const teamId = useTeamId()
  const [isFolded, setFolded] = useStored(`facet-folded-${facet.id}`, false, isFlag)
  const [find, setFind] = useState('')
  const settled = useSettled(find)
  const isLevel = facet.id === 'level'
  const asked = facet.own
    ? facet.own.type === 'log_attribute'
      ? { facetAttribute: facet.own.key }
      : { facetResourceAttribute: facet.own.key }
    : { facetField: isLevel ? 'severity_text' : 'service_name' }
  const values = useQuery({ ...facetQuery(teamId, filter, asked, isLevel ? '' : settled), enabled: !isFolded })
  const { key, type } = filterOf(facet)
  const filters = search.filters ?? []

  // Levels and services have lists of their own in the address. What is left out is a filter like others.
  const list: readonly string[] | undefined = facet.own ? undefined : isLevel ? search.levels : search.services
  const stateOf = (value: string): Choice => (list?.includes(value) ? 'include' : choiceOf(filters, key, type, value))
  const change = (value: string) => {
    const state = stateOf(value)
    if (facet.own) {
      const next = cycle(filters, key, type, value)
      onChange({ filters: next.length > 0 ? next : undefined })
      return
    }
    const without = (list ?? []).filter((one) => one !== value)
    const nextList = state === undefined ? [...without, value] : without
    // From asked for to left out, and from there to neither.
    const start: AttributeFilter[] = state === 'include' ? cycle(filters, key, type, value) : filters
    const nextFilters = state === undefined ? filters : cycle(start, key, type, value)
    const lists = isLevel ? { levels: nextList.length > 0 ? (nextList as Level[]) : undefined } : { services: nextList.length > 0 ? nextList : undefined }
    onChange({ ...lists, filters: nextFilters.length > 0 ? nextFilters : undefined })
  }

  const counted = values.data?.results ?? []
  const chosen = [
    ...(list ?? []),
    ...filters.filter((one) => one.key === key && one.type === type && ['exact', 'is_not'].includes(one.operator)).flatMap(({ value = [] }) => value),
  ]
  const count = (value: string) => counted.find((one) => one.value === value)?.count ?? 0
  // A choice stays in sight, also when nothing has it at this time.
  const rows: FacetValue[] = isLevel
    ? LEVELS.map((value) => ({ value, count: count(value) }))
    : [...[...new Set(chosen)].filter((value) => !counted.some((one) => one.value === value)).map((value) => ({ value, count: 0 })), ...counted]
  const Icon = isFolded ? ChevronRight : ChevronDown
  return (
    <section role="group" aria-label={facet.label} className="border-b border-line py-1 last:border-b-0">
      <div className="flex items-center">
        <button
          type="button"
          aria-expanded={!isFolded}
          onClick={() => setFolded(!isFolded)}
          className="flex h-7 min-w-0 flex-1 items-center gap-1 rounded-sm px-1 text-left font-medium hover:bg-sunken"
        >
          <Icon size={14} className="shrink-0 text-muted" aria-hidden />
          <span className="truncate" title={facet.own?.key ?? facet.label}>
            {facet.label}
          </span>
        </button>
        {onRemove && <IconButton size="sm" label={`Remove facet ${facet.label}`} icon={<X size={14} aria-hidden />} onClick={onRemove} />}
      </div>
      {!isFolded && (
        <>
          {!isLevel && (rows.length > 7 || find !== '') && (
            <div className="px-1 py-1">
              <Input type="search" aria-label={`Search in ${facet.label}`} placeholder="Search…" value={find} onValueChange={setFind} />
            </div>
          )}
          {values.error ? (
            <p className="px-2 py-1 text-xs text-muted">
              Couldn&apos;t load values.{' '}
              <button type="button" className="text-accent hover:underline" onClick={() => void values.refetch()}>
                Retry
              </button>
            </p>
          ) : values.isPending ? (
            <div className="flex flex-col gap-1 p-1">
              <Skeleton />
              <Skeleton className="h-4 w-2/3" />
            </div>
          ) : rows.length === 0 ? (
            <p className="px-2 py-1 text-xs text-muted">No values</p>
          ) : (
            <ul className={cx('max-h-75 overflow-y-auto', values.isPlaceholderData && 'opacity-60')}>
              {rows.map((row) => (
                <li key={row.value}>
                  <ValueButton
                    {...row}
                    state={stateOf(row.value)}
                    colour={isLevel ? COLOURS[row.value] : undefined}
                    onClick={() => change(row.value)}
                  />
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </section>
  )
}

const STATES = { include: 'only these', exclude: 'left out' } as const

function ValueButton({ value, count, state, colour, onClick }: FacetValue & { state: Choice; colour: string | undefined; onClick: () => void }) {
  return (
    <button
      type="button"
      aria-pressed={state === undefined ? false : state === 'include' ? true : 'mixed'}
      onClick={onClick}
      title={value}
      className={cx(
        'flex h-6 w-full items-center gap-1.5 rounded-sm px-2 text-left text-xs hover:bg-sunken pointer-coarse:h-10',
        state === 'include' && 'bg-accent-soft font-medium text-accent',
      )}
    >
      {state === 'exclude' ? (
        <Minus size={12} className="shrink-0 text-danger" aria-hidden />
      ) : (
        colour !== undefined && <span aria-hidden className="size-2 shrink-0 rounded-full" style={{ background: colour }} />
      )}
      <span className={cx('min-w-0 flex-1 truncate', state === 'exclude' && 'text-danger line-through', state === undefined && count === 0 && 'text-muted')}>
        {value}
      </span>
      {state !== undefined && <span className="sr-only">{STATES[state]}</span>}
      <span className="shrink-0 text-muted tabular-nums" title={formatNumber(count)}>
        {formatCompact(count)}
      </span>
    </button>
  )
}
