import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, linkOptions, useNavigate } from '@tanstack/react-router'
import { FlaskConical, Info, Plus, Tags, TrendingDown, TrendingUp } from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Badge } from '@/components/badge'
import { BulkBar } from '@/components/bulk-bar'
import { Button, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable, type Sort } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { useProjectTags } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { displayName } from '@/features/auth/api'
import { History } from '@/features/discussion'
import { TagsDialog } from '@/features/flags/bulk'
import { PageCount, Pager } from '@/features/flags/pager'
import { PickMany } from '@/features/flags/pick-many'
import { membersQuery } from '@/features/settings/api'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'
import { useSettled } from '@/lib/use-settled'

import { type Experiment, experimentsQuery, keys, type ListFilter, matchingExperiments, shippedVariant, tagExperiments, velocityQuery } from './api'
import { useExperimentActions } from './experiment-actions'
import { Holdouts } from './holdouts'
import { isOld } from './metric'
import { ProjectSettings } from './project-defaults'
import { durationText, remainingText } from './remaining'
import { type LIST_TABS, type ListSearch, ORDERS, STATUSES } from './routes'
import { SharedMetrics } from './shared-metrics'
import { ConclusionMark, ShippedBadge, StatusBadge, statusLabel } from './status'

const route = getRouteApi('/signed-in/project/$teamId/experiments')

type TabName = (typeof LIST_TABS)[number]

export function ExperimentsPage() {
  const teamId = useTeamId()
  const { tab = 'experiments' } = route.useSearch()
  const navigate = route.useNavigate()
  const goto = useNavigate()
  useShortcut('mod+n', 'New experiment', () => void goto({ to: '/project/$teamId/experiments/new', params: { teamId }, search: {} }), {
    group: 'Experiments',
  })
  return (
    <>
      <SceneHeader
        name="Experiments"
        // The tabs of metrics and holdouts have a button of their own.
        actions={
          tab !== 'shared-metrics' &&
          tab !== 'holdouts' && (
            <LinkButton variant="primary" icon={<Plus size={14} aria-hidden />} to="/project/$teamId/experiments/new" params={{ teamId }} search={{}}>
              New experiment
            </LinkButton>
          )
        }
      />
      <Tabs<TabName>
        label="Experiments"
        value={tab}
        onChange={(next) => void navigate({ search: (before) => ({ ...before, tab: next === 'experiments' ? undefined : next }) })}
        tabs={[
          { value: 'experiments', label: 'Experiments', content: <List /> },
          { value: 'shared-metrics', label: 'Shared metrics', content: <SharedMetrics /> },
          { value: 'holdouts', label: 'Holdout groups', content: <Holdouts /> },
          { value: 'history', label: 'History', content: <History scope="Experiment" /> },
          { value: 'settings', label: 'Settings', content: <ProjectSettings /> },
        ]}
      />
    </>
  )
}

const PAGE = 100
const ALL = '\0'
const FILTERS = ['search', 'status', 'by', 'tags', 'without', 'archived'] as const
const STATUS_OPTIONS = [{ value: ALL, label: 'All' }, ...STATUSES.map((value) => ({ value, label: statusLabel(value) }))] as const

const list = (values: readonly (string | number)[] | undefined) => (values === undefined ? undefined : JSON.stringify(values))
const toFilter = ({ search, status, by, tags, without, archived }: ListSearch): ListFilter => ({
  archived: archived ?? false,
  search,
  status,
  created_by_id: list(by),
  tags: list(tags),
  excluded_tags: list(without),
})

function toSort(order: ListSearch['order']): Sort {
  const name = order ?? '-created_at'
  return { column: name.replace('-', ''), descending: name.startsWith('-') }
}

const nothing = <span className="text-muted">—</span>

function List() {
  const { team, organization } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const box = useRef<HTMLDivElement>(null)
  const page = Math.max(1, Math.floor(search.page ?? 1))
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim())
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const setSearch = (next: ListSearch) => void navigate({ search: (before) => ({ ...before, page: undefined, ...next }), replace: true })
  useShortcut('mod+f', 'Search experiments', () => box.current?.querySelector('input')?.focus(), { group: 'Experiments' })
  useListMemory({
    key: 'experiments',
    search,
    navigate: (next) => {
      setText(next.search ?? '')
      void navigate({ search: next, replace: true })
    },
    keep: [...FILTERS, 'order'],
  })
  useEffect(() => {
    const next = settled === '' ? undefined : settled
    void navigate({ search: (before) => (before.search === next ? before : { ...before, search: next, page: undefined }), replace: true })
  }, [navigate, settled])
  const filter = toFilter(search)
  const experiments = useQuery({
    ...experimentsQuery(team.id, { ...filter, order: search.order ?? '-created_at', limit: PAGE, offset: (page - 1) * PAGE }),
    placeholderData: keepPreviousData,
  })
  const members = useQuery(membersQuery(organization.id))
  const tags = useProjectTags(team.id)
  const actions = useExperimentActions()
  const count = experiments.data?.count ?? 0
  const isFiltered = FILTERS.some((name) => search[name] !== undefined)
  const tagOptions = (tags.data ?? []).map((tag) => ({ value: tag, label: tag }))
  const clear = () => {
    setText('')
    setSearch(Object.fromEntries(FILTERS.map((name) => [name, undefined])))
  }
  const columns: Column<Experiment>[] = [
    {
      id: 'name',
      header: 'Name',
      width: '40%',
      sortValue: ({ name }) => name,
      cell: (row) => {
        const shipped = shippedVariant(row)
        return (
          <span className="flex min-w-0 flex-col">
            <span className="flex flex-wrap items-center gap-1.5 font-medium wrap-anywhere">
              {row.name}
              {[...row.metrics, ...row.metrics_secondary].some(isOld) && <Badge tone="warning">Legacy</Badge>}
              {shipped !== undefined && <ShippedBadge variant={shipped} />}
            </span>
            {row.description && <span className="line-clamp-2 text-xs font-normal text-muted">{row.description}</span>}
          </span>
        )
      },
    },
    {
      id: 'tags',
      header: 'Tags',
      belowOnPhone: true,
      cell: (row) => (
        <span className="flex flex-wrap gap-1">
          {row.tags.map((tag) => (
            <button key={tag} type="button" aria-label={`Only experiments with the tag ${tag}`} onClick={() => setSearch({ tags: [tag] })}>
              <Badge>{tag}</Badge>
            </button>
          ))}
        </span>
      ),
    },
    {
      id: 'created_by',
      header: 'Created by',
      belowOnPhone: true,
      sortValue: ({ created_by: person }) => person?.first_name || person?.email,
      cell: ({ created_by }) => <Author of={created_by} />,
    },
    { id: 'created_at', header: 'Created', align: 'right', belowOnPhone: true, sortValue: (row) => row.created_at, cell: (row) => <TimeAgo value={row.created_at} /> },
    {
      id: 'start_date',
      header: 'Started',
      align: 'right',
      belowOnPhone: true,
      sortValue: (row) => row.start_date,
      cell: (row) => (row.start_date === null ? nothing : <TimeAgo value={row.start_date} />),
    },
    { id: 'duration', header: 'Duration', align: 'right', belowOnPhone: true, sortValue: () => 0, cell: (row) => durationText(row) },
    { id: 'remaining', header: 'Remaining', belowOnPhone: true, cell: (row) => remainingText(row) },
    { id: 'status', header: 'Status', sortValue: (row) => STATUSES.indexOf(row.status), cell: ({ status }) => <StatusBadge status={status} /> },
    {
      id: 'conclusion',
      header: 'Result',
      belowOnPhone: true,
      sortValue: (row) => row.conclusion,
      cell: (row) => (row.conclusion ? <ConclusionMark value={row.conclusion} comment={row.conclusion_comment} /> : nothing),
    },
  ]
  const named = (name: string, control: ReactNode) => (
    <span className="flex items-center gap-1.5">
      <b aria-hidden className="text-xs font-semibold">
        {name}
      </b>
      {control}
    </span>
  )
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div role="search" className="flex min-w-0 flex-1 basis-80 flex-wrap items-center gap-x-3 gap-y-2">
          <div ref={box} className="w-full max-w-80">
            <Input type="search" aria-label="Search experiments" placeholder="Search by name or flag" value={text} onValueChange={setText} />
          </div>
          {named(
            'Status',
            <Select
              inline
              aria-label="Status"
              options={STATUS_OPTIONS}
              value={search.status ?? ALL}
              onChange={(next) => setSearch({ status: STATUSES.find((status) => status === next) })}
            />,
          )}
          {named(
            'Created by',
            <PickMany
              label="Created by"
              none="Any user"
              options={(members.data ?? []).map(({ user, user_id }) => ({ value: user_id, label: displayName(user) }))}
              values={search.by ?? []}
              onChange={(by) => setSearch({ by: by.length === 0 ? undefined : by })}
            />,
          )}
          {named(
            'Tags',
            <PickMany label="Tags" none="Any tags" options={tagOptions} values={search.tags ?? []} onChange={(next) => setSearch({ tags: next.length === 0 ? undefined : next })} />,
          )}
          {named(
            'Exclude tags',
            <PickMany label="Exclude tags" none="No tags" options={tagOptions} values={search.without ?? []} onChange={(next) => setSearch({ without: next.length === 0 ? undefined : next })} />,
          )}
          {named(
            'Archived',
            <Select
              inline
              aria-label="Archived"
              options={[
                { value: 'active', label: 'Active' },
                { value: 'archived', label: 'Archived' },
              ]}
              value={search.archived ? 'archived' : 'active'}
              onChange={(next) => setSearch({ archived: next === 'archived' ? true : undefined })}
            />,
          )}
        </div>
        <Velocity />
      </div>
      <div className="flex min-h-7 flex-wrap items-center justify-between gap-2">
        <PageCount page={page} size={PAGE} count={count} noun={['experiment', 'experiments']} />
        <Selected selected={selected} onSelect={setSelected} filter={filter} count={count} />
      </div>
      <Panel flush>
        <DataTable
          label="Experiments"
          columns={columns}
          rows={experiments.data?.results}
          rowKey={(row) => row.id}
          error={experiments.error}
          onRetry={() => void experiments.refetch()}
          rowLink={({ id }) =>
            linkOptions({ to: '/project/$teamId/experiments/$experimentId', params: { teamId: team.id, experimentId: String(id) }, search: {} })
          }
          rowMenu={actions.rowMenu}
          selection={{ selected, onChange: setSelected }}
          sort={toSort(search.order)}
          onSortChange={({ column, descending }) => setSearch({ order: ORDERS.find((order) => order === `${descending ? '-' : ''}${column}`) })}
          empty={
            isFiltered ? (
              <p className="px-4 py-6 text-muted">
                No results for this filter, change filter or create a new experiment.{' '}
                <Button size="sm" onClick={clear}>
                  Clear filters
                </Button>
              </p>
            ) : (
              <EmptyState icon={<FlaskConical size={20} aria-hidden />} title="No experiments yet">
                Show different people different variants, and see which one does better.
              </EmptyState>
            )
          }
        />
        <Pager page={page} size={PAGE} count={count} noun={['experiment', 'experiments']} onChange={(next) => setSearch({ page: next === 1 ? undefined : next })} />
      </Panel>
      {actions.dialogs}
    </div>
  )
}

interface SelectedProps {
  selected: Set<string>
  onSelect: (selected: Set<string>) => void
  filter: ListFilter
  /** Of all that fit, also on other pages. */
  count: number
}

function Selected({ selected, onSelect, filter, count }: SelectedProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [isTagging, setTagging] = useState(false)
  const [allIds, setAllIds] = useState<number[] | null>(null)
  const ids = [...selected].map(Number)
  const isAll = allIds !== null && ids.length === allIds.length && allIds.every((id) => selected.has(String(id)))
  const selectAll = useMutation({
    mutationFn: () => matchingExperiments(teamId, filter),
    onSuccess: (found) => {
      setAllIds(found.ids)
      onSelect(new Set(found.ids.map(String)))
    },
    onError: (error) => toast.error("Couldn't select all matching experiments", error.message),
  })
  return (
    <>
      <BulkBar count={ids.length} onClear={() => onSelect(new Set())}>
        {isAll && <span className="text-muted">All {ids.length} matching experiments selected</span>}
        {!isAll && ids.length >= PAGE && count > ids.length && (
          <Button size="sm" loading={selectAll.isPending} onClick={() => selectAll.mutate()}>
            Select all {count} matching experiments
          </Button>
        )}
        <Button
          size="sm"
          icon={<Tags size={14} aria-hidden />}
          disabledReason={ids.length > 500 ? 'Up to 500 experiments at once.' : undefined}
          onClick={() => setTagging(true)}
        >
          Update tags
        </Button>
      </BulkBar>
      {isTagging && (
        <TagsDialog
          what="experiment"
          count={ids.length}
          onClose={() => setTagging(false)}
          save={(action, tags) => tagExperiments(teamId, { ids, action, tags })}
          onSaved={({ updated, skipped }) => {
            setTagging(false)
            onSelect(new Set())
            void client.invalidateQueries({ queryKey: keys.all(teamId) })
            void client.invalidateQueries({ queryKey: ['tags', teamId] })
            const title = `Tags of ${plural(updated.length, 'experiment')} updated`
            if (skipped.length > 0) toast.error(title, `${plural(skipped.length, 'experiment')} left out: ${skipped[0]?.reason ?? ''}`)
            else toast.success(title)
          }}
        />
      )}
    </>
  )
}

/** How much the team experiments. Not worth a place before there is some of it. */
function Velocity() {
  const stats = useQuery(velocityQuery(useTeamId()))
  if (!stats.data || stats.data.launched_last_30d <= 3) return null
  const { launched_last_30d: launched, percent_change: change, active_experiments: running, completed_last_30d: completed } = stats.data
  const number = (value: number, label: string, more?: ReactNode) => (
    <div className="flex flex-col">
      <dt className="order-last text-xs text-muted">{label}</dt>
      <dd className="flex items-center gap-1 text-base font-semibold tabular-nums">
        {value}
        {more}
      </dd>
    </div>
  )
  return (
    <section aria-label="Velocity" className="flex items-center gap-4 rounded-lg border border-line bg-surface px-3 py-2">
      <Tooltip content="How many experiments your team launches, runs and completes. The number of launches is compared with the 30 days before.">
        <span tabIndex={0} className="flex items-center gap-1 rounded-sm font-medium">
          Velocity <Info size={14} aria-hidden className="text-muted" />
        </span>
      </Tooltip>
      <dl className="flex gap-4">
        {number(
          launched,
          'launched (30d)',
          change !== 0 && (
            <span className={cx('flex items-center gap-0.5 text-xs font-medium', change > 0 ? 'text-success' : 'text-danger')}>
              {change > 0 ? <TrendingUp size={14} aria-label="More by" /> : <TrendingDown size={14} aria-label="Fewer by" />}
              {Math.abs(change)}%
            </span>
          ),
        )}
        {number(running, 'running')}
        {number(completed, 'completed')}
      </dl>
    </section>
  )
}
