import { useQuery } from '@tanstack/react-query'
import { linkOptions } from '@tanstack/react-router'
import { Copy, Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Author } from '@/components/author'
import { Banner } from '@/components/banner'
import { LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { Panel } from '@/components/page'
import { Select } from '@/components/select'
import { type Column, DataTable } from '@/components/table'
import { TagEditor } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { PageCount } from '@/features/flags/pager'
import { PickMany } from '@/features/flags/pick-many'

import { type Metric, type Person, type SharedMetric, sharedMetricsQuery } from './api'
import { isOld, METRIC_TYPES } from './metric'
import { MetricTypeBadge } from './metric-type'
import { DeleteSharedMetric, useSharedTags } from './shared-metric-actions'

const ANY = '\0'
const nameOf = (person: Person) => person.first_name || person.email

/** The tab of the list with the metrics that several experiments use. */
export function SharedMetrics() {
  const { team } = useCurrentProject()
  const metrics = useQuery(sharedMetricsQuery(team.id))
  const setTags = useSharedTags()
  const [deleting, setDeleting] = useState<SharedMetric | null>(null)
  const [search, setSearch] = useState('')
  const [by, setBy] = useState<string[]>([])
  const [tags, setTagFilter] = useState<string[]>([])
  const [type, setType] = useState<Metric['metric_type'] | typeof ANY>(ANY)
  const all = metrics.data?.results
  const wanted = search.trim().toLowerCase()
  const rows = all?.filter(
    ({ name, description, created_by: person, tags: own, query }) =>
      `${name} ${description ?? ''}`.toLowerCase().includes(wanted) &&
      (by.length === 0 || (person !== null && by.includes(person.email))) &&
      (tags.length === 0 || tags.some((tag) => own.includes(tag))) &&
      (type === ANY || (!isOld(query) && query.metric_type === type)),
  )
  const people = new Map((all ?? []).flatMap(({ created_by: person }) => (person ? [[person.email, nameOf(person)] as const] : [])))
  const known = [...new Set((all ?? []).flatMap((metric) => metric.tags))].toSorted((a, b) => a.localeCompare(b))
  const isFiltered = wanted !== '' || by.length > 0 || tags.length > 0 || type !== ANY
  const columns: Column<SharedMetric>[] = [
    { id: 'name', header: 'Name', sortValue: ({ name }) => name, cell: ({ name }) => <span className="font-medium wrap-anywhere">{name}</span> },
    { id: 'description', header: 'Description', belowOnPhone: true, cell: ({ description }) => description },
    {
      id: 'tags',
      header: 'Tags',
      belowOnPhone: true,
      cell: ({ id, tags: own }) => (
        // Above the link of the row.
        <div className="relative z-1 w-fit min-w-32">
          <TagEditor tags={own} onChange={(next) => setTags.mutateAsync({ id, tags: next })} />
        </div>
      ),
    },
    { id: 'type', header: 'Type', cell: ({ query }) => <MetricTypeBadge metric={query} /> },
    {
      id: 'created_by',
      header: 'Created by',
      belowOnPhone: true,
      sortValue: ({ created_by: person }) => person && nameOf(person),
      cell: ({ created_by }) => <Author of={created_by} />,
    },
    { id: 'created_at', header: 'Created', align: 'right', belowOnPhone: true, sortValue: (row) => row.created_at, cell: (row) => <TimeAgo value={row.created_at} /> },
  ]
  const label = (name: string) => (
    <b aria-hidden className="text-xs font-semibold">
      {name}
    </b>
  )
  return (
    <div className="flex flex-col gap-4">
      <Banner>
        Shared metrics let you create reusable metrics that you can quickly add to any experiment. They are ideal for tracking key metrics like
        conversion rates or revenue across different experiments without having to set them up each time.
      </Banner>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div role="search" className="flex flex-wrap items-center gap-x-3 gap-y-2">
          <div className="w-full sm:w-64">
            <Input type="search" aria-label="Search shared metrics" placeholder="Search shared metrics..." value={search} onValueChange={setSearch} />
          </div>
          <span className="flex items-center gap-1.5">
            {label('Created by')}
            <PickMany label="Created by" none="Any user" options={[...people].map(([value, name]) => ({ value, label: name }))} values={by} onChange={setBy} />
          </span>
          <span className="flex items-center gap-1.5">
            {label('Tags')}
            <PickMany label="Tags" none="Any tags" options={known.map((tag) => ({ value: tag, label: tag }))} values={tags} onChange={setTagFilter} />
          </span>
          <span className="flex items-center gap-1.5">
            {label('Type')}
            <Select
              inline
              aria-label="Type"
              options={[{ value: ANY, label: 'Any type' }, ...METRIC_TYPES.map(({ value, label: name }) => ({ value, label: name }))]}
              value={type}
              onChange={setType}
            />
          </span>
          <PageCount page={1} size={500} count={rows?.length ?? 0} noun={['metric', 'metrics']} />
        </div>
        <LinkButton variant="primary" icon={<Plus size={14} aria-hidden />} to="/project/$teamId/experiments/shared-metrics/new" params={{ teamId: team.id }} search={{}}>
          New shared metric
        </LinkButton>
      </div>
      <Panel flush>
        <DataTable
          label="Shared metrics"
          columns={columns}
          rows={rows}
          rowKey={(row) => row.id}
          error={metrics.error}
          onRetry={() => void metrics.refetch()}
          rowLink={({ id }) =>
            linkOptions({ to: '/project/$teamId/experiments/shared-metrics/$metricId', params: { teamId: team.id, metricId: String(id) } })
          }
          rowMenu={(metric) => [
            {
              label: 'Edit',
              icon: <Pencil size={14} aria-hidden />,
              link: { to: '/project/$teamId/experiments/shared-metrics/$metricId', params: { teamId: team.id, metricId: String(metric.id) } },
            },
            {
              label: 'Duplicate',
              icon: <Copy size={14} aria-hidden />,
              disabledReason: isOld(metric.query) ? 'Metrics of an older version cannot be duplicated' : undefined,
              link: { to: '/project/$teamId/experiments/shared-metrics/new', params: { teamId: team.id }, search: { from: metric.id } },
            },
            { label: 'Delete', danger: true, icon: <Trash2 size={14} aria-hidden />, onSelect: () => setDeleting(metric) },
          ]}
          empty={
            <p className="px-4 py-6 text-muted">
              {isFiltered ? 'No shared metrics match these filters. Try changing or clearing them.' : "You haven't created any shared metrics yet."}
            </p>
          }
        />
      </Panel>
      {deleting && <DeleteSharedMetric metric={deleting} onClose={() => setDeleting(null)} />}
    </div>
  )
}
