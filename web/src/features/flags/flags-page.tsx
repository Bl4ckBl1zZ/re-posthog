import { keepPreviousData, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, linkOptions, useNavigate } from '@tanstack/react-router'
import {
  Braces,
  ChevronDown,
  CirclePercent,
  Crosshair,
  Lock,
  Plus,
  Settings,
  Shuffle,
  TestTubeDiagonal,
  UsersRound,
} from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'

import { type Page, request } from '@/api/request'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Badge } from '@/components/badge'
import { Button, IconButton, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { Panel } from '@/components/page'
import { describeFilter } from '@/components/property-filter'
import { useGroupTypes } from '@/components/property-filter/api'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { type Column, DataTable, type Sort } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { useProjectTags } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { Tooltip } from '@/components/tooltip'
import { displayName } from '@/features/auth/api'
import { History } from '@/features/discussion'
import { membersQuery } from '@/features/settings/api'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'
import { useSettled } from '@/lib/use-settled'

import { type FeatureFlag, flagsKey, flagsPath, type FlagsQuery } from './api'
import { FlagBulkBar } from './bulk'
import { ActiveSwitch, useFlagActions } from './flag-actions'
import { describeRollout, groupOf, TEMPLATES, variantsOf } from './model'
import { PageCount, Pager } from './pager'
import { PickMany } from './pick-many'
import { ProjectsGrid } from './projects-grid'
import { type FlagsSearch, type LIST_TABS, ORDERS } from './routes'
import { FlagSettingsDialog } from './settings-dialog'

const route = getRouteApi('/signed-in/project/$teamId/feature_flags')

const PAGE = 100
const ALL = '\0'
const TYPE_OPTIONS = [
  { value: ALL, label: 'All' },
  { value: 'boolean', label: 'Boolean' },
  { value: 'multivariant', label: 'Multiple variants' },
  { value: 'experiment', label: 'Experiment' },
  { value: 'remote_config', label: 'Remote config' },
] as const
const STATE_OPTIONS = [
  { value: ALL, label: 'All' },
  { value: 'on', label: 'Enabled' },
  { value: 'off', label: 'Disabled' },
  { value: 'stale', label: 'Stale', description: 'Enabled for over 30 days, with the same result for everybody' },
  { value: 'archived', label: 'Archived' },
  { value: 'deleted', label: 'Deleted' },
] as const
const RUNTIME_OPTIONS = [
  { value: ALL, label: 'Any' },
  { value: 'all', label: 'All' },
  { value: 'client', label: 'Client' },
  { value: 'server', label: 'Server' },
] as const
const RUNTIME_LABELS = { all: 'All', client: 'Client', server: 'Server' }

const list = (values: readonly (string | number)[] | undefined) => (values === undefined ? undefined : JSON.stringify(values))
const toQuery = ({ search, state, type, by, tags, without, runtime }: FlagsSearch): FlagsQuery => ({
  search,
  type,
  active: state === 'on' ? 'true' : state === 'off' ? 'false' : state === 'stale' ? 'STALE' : undefined,
  archived: state === 'archived' ? true : undefined,
  deleted: state === 'deleted' ? true : undefined,
  created_by_id: list(by),
  tags: list(tags),
  excluded_tags: list(without),
  evaluation_runtime: runtime,
})

function toSort(order: FlagsSearch['order']): Sort {
  const name = order ?? '-created_at'
  return { column: name.replace('-', ''), descending: name.startsWith('-') }
}

export function FlagsPage() {
  const { tab = 'overview' } = route.useSearch()
  const teamId = useTeamId()
  const navigate = route.useNavigate()
  const goto = useNavigate()
  const [hasSettings, setHasSettings] = useState(false)
  useShortcut('mod+n', 'New feature flag', () => void goto({ to: '/project/$teamId/feature_flags/templates', params: { teamId } }), {
    group: 'Feature flags',
  })
  return (
    <>
      <SceneHeader
        name="Feature flags"
        description="Use feature flags to safely deploy and roll back new features in an easy-to-manage way. Roll variants out to certain groups, a percentage of users, or everyone all at once."
        actions={
          <>
            <IconButton label="Feature flag settings" icon={<Settings size={16} aria-hidden />} onClick={() => setHasSettings(true)} />
            <NewFlag />
          </>
        }
      />
      <Tabs<(typeof LIST_TABS)[number]>
        label="Feature flags"
        value={tab}
        onChange={(next) => void navigate({ search: (before) => ({ ...before, tab: next === 'overview' ? undefined : next }) })}
        tabs={[
          { value: 'overview', label: 'Overview', content: <Overview /> },
          { value: 'projects', label: 'Projects', content: <ProjectsGrid /> },
          { value: 'history', label: 'History', content: <History scope="FeatureFlag" /> },
        ]}
      />
      {hasSettings && <FlagSettingsDialog onClose={() => setHasSettings(false)} />}
    </>
  )
}

const TEMPLATE_ICONS: Record<string, ReactNode> = {
  simple: <CirclePercent size={16} aria-hidden />,
  targeted: <Crosshair size={16} aria-hidden />,
  multivariate: <Shuffle size={16} aria-hidden />,
  'targeted-multivariate': <UsersRound size={16} aria-hidden />,
  'remote-config': <Braces size={16} aria-hidden />,
}
export const templateIcon = (id: string) => TEMPLATE_ICONS[id]

function Entry({ name, children }: { name: string; children: ReactNode }) {
  return (
    <span className="flex flex-col">
      <strong className="font-medium">{name}</strong>
      <span className="text-xs text-muted">{children}</span>
    </span>
  )
}

/** "New" leads to all templates, and its arrow lists them. */
function NewFlag() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const start = (template: string) =>
    void navigate({ to: '/project/$teamId/feature_flags/new', params: { teamId }, search: { template } })
  return (
    <span className="flex">
      <span className="[&>*]:rounded-r-none">
        <LinkButton variant="primary" icon={<Plus size={14} aria-hidden />} to="/project/$teamId/feature_flags/templates" params={{ teamId }}>
          New
        </LinkButton>
      </span>
      <span className="border-l border-surface/40 [&>*]:rounded-l-none">
        <Menu align="end" trigger={<IconButton variant="primary" label="New from a template" icon={<ChevronDown size={14} aria-hidden />} />}>
          {TEMPLATES.filter(({ id }) => id !== 'remote-config').map(({ id, name, description }) => (
            <MenuItem key={id} icon={templateIcon(id)} onSelect={() => start(id)}>
              <Entry name={name}>{description}</Entry>
            </MenuItem>
          ))}
          <MenuSeparator />
          <MenuItem icon={templateIcon('remote-config')} onSelect={() => start('remote-config')}>
            <Entry name="Remote config">Deliver configuration values to your app</Entry>
          </MenuItem>
          <MenuSeparator />
          <MenuItem
            icon={<TestTubeDiagonal size={16} aria-hidden />}
            onSelect={() => void navigate({ to: '/project/$teamId/experiments/new', params: { teamId } })}
          >
            <Entry name="Experiment">Run A/B tests with statistical analysis</Entry>
          </MenuItem>
        </Menu>
      </span>
    </span>
  )
}

const FILTERS = ['search', 'state', 'type', 'by', 'tags', 'without', 'runtime'] as const

function Overview() {
  const { team, organization } = useCurrentProject()
  const teamId = team.id
  const queryClient = useQueryClient()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const page = Math.max(1, Math.floor(search.page ?? 1))
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim())
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const setSearch = (next: FlagsSearch) =>
    void navigate({ search: (before) => ({ ...before, page: undefined, ...next }), replace: true })
  useListMemory({
    key: 'flags',
    search,
    navigate: (next) => {
      setText(next.search ?? '')
      void navigate({ search: next, replace: true })
    },
    keep: [...FILTERS, 'order'],
  })
  useEffect(() => {
    const next = settled === '' ? undefined : settled
    void navigate({
      search: (before) => (before.search === next ? before : { ...before, search: next, page: undefined }),
      replace: true,
    })
  }, [settled, navigate])

  const query = toQuery(search)
  const all = { ...query, order: search.order, limit: PAGE, offset: (page - 1) * PAGE }
  const flags = useQuery({
    queryKey: [...flagsKey(teamId), 'list', all],
    queryFn: ({ signal }) => request<Page<FeatureFlag>>('GET', flagsPath(teamId), { query: all, signal }),
    placeholderData: keepPreviousData,
  })
  const count = flags.data?.count ?? 0
  const isFiltered = FILTERS.some((name) => search[name] !== undefined)
  const members = useQuery(membersQuery(organization.id))
  const tags = useProjectTags(teamId)
  const types = useGroupTypes(teamId)
  const audienceOf = (index: number | null) => {
    const type = types.data?.find((item) => item.group_type_index === index)
    return index === null ? 'users' : (type?.name_plural ?? type?.group_type ?? 'groups').toLowerCase()
  }
  const actions = useFlagActions()
  const tagOptions = (tags.data ?? []).map((tag) => ({ value: tag, label: tag }))
  const clear = () => {
    setText('')
    setSearch(Object.fromEntries(FILTERS.map((name) => [name, undefined])))
  }

  // Those that nobody gets step back.
  const cellStyle = (flag: FeatureFlag) => (flag.active ? undefined : { color: 'var(--color-muted)' })
  const columns: Column<FeatureFlag>[] = [
    {
      id: 'key',
      header: 'Key',
      width: '40%',
      sortValue: (flag) => flag.key,
      cell: (flag) => (
        <span className="flex min-w-0 flex-col">
          <span className="flex items-center gap-1.5 font-medium wrap-anywhere">
            {flag.key}
            {!flag.can_edit && <Lock size={12} aria-label="You may not edit this flag" />}
          </span>
          {flag.name && <span className="line-clamp-2 text-xs font-normal text-muted">{flag.name}</span>}
        </span>
      ),
    },
    { id: 'type', header: 'Type', belowOnPhone: true, width: '7.5rem', cell: (flag) => <FlagTypes flag={flag} /> },
    {
      id: 'tags',
      header: 'Tags',
      belowOnPhone: true,
      cell: (flag) => (
        <span className="flex flex-wrap gap-1">
          {flag.tags.map((tag) => (
            <button key={tag} type="button" aria-label={`Only flags with the tag ${tag}`} onClick={() => setSearch({ tags: [tag] })}>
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
      sortValue: (flag) => flag.created_by?.first_name,
      cell: ({ created_by }) => <Author of={created_by} />,
    },
    {
      id: 'created_at',
      header: 'Created',
      align: 'right',
      belowOnPhone: true,
      sortValue: (flag) => flag.created_at,
      cell: (flag) => <TimeAgo value={flag.created_at} />,
    },
    {
      id: 'updated_at',
      header: 'Updated',
      align: 'right',
      belowOnPhone: true,
      sortValue: (flag) => flag.updated_at,
      cell: (flag) => <TimeAgo value={flag.updated_at} />,
    },
    {
      id: 'rollout',
      header: 'Release conditions',
      belowOnPhone: true,
      width: '17.5rem',
      cell: (flag) => <Rollout flag={flag} audienceOf={audienceOf} />,
    },
    {
      id: 'active',
      header: 'Status',
      width: '6.25rem',
      sortValue: (flag) => Number(flag.active),
      cell: (flag) => <ActiveSwitch flag={flag} onAsk={() => actions.ask('state', flag)} />,
    },
    {
      id: 'runtime',
      header: 'Runtime',
      belowOnPhone: true,
      width: '6rem',
      cell: (flag) => <Badge>{RUNTIME_LABELS[flag.evaluation_runtime]}</Badge>,
    },
  ]

  const filter = (name: string, control: ReactNode) => (
    <span className="flex items-center gap-1.5">
      <b aria-hidden className="text-xs font-semibold">
        {name}
      </b>
      {control}
    </span>
  )
  return (
    <div className="flex flex-col gap-3">
      <div role="search" className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
        <div className="w-full max-w-80">
          <Input
            type="search"
            aria-label="Search flags"
            placeholder="Search for feature flags (or experiment keys)"
            value={text}
            onValueChange={setText}
          />
        </div>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
          {filter(
            'Type',
            <Select inline aria-label="Type" options={TYPE_OPTIONS} value={search.type ?? ALL} onChange={(type) => setSearch({ type: type === ALL ? undefined : type })} />,
          )}
          {filter(
            'Status',
            <Select inline aria-label="Status" options={STATE_OPTIONS} value={search.state ?? ALL} onChange={(state) => setSearch({ state: state === ALL ? undefined : state })} />,
          )}
          {filter(
            'Created by',
            <PickMany
              label="Created by"
              none="Any user"
              options={(members.data ?? []).map(({ user, user_id }) => ({ value: user_id, label: displayName(user) }))}
              values={search.by ?? []}
              onChange={(by) => setSearch({ by: by.length === 0 ? undefined : by })}
            />,
          )}
          {filter(
            'Tags',
            <PickMany label="Tags" none="Any tags" options={tagOptions} values={search.tags ?? []} onChange={(next) => setSearch({ tags: next.length === 0 ? undefined : next })} />,
          )}
          {filter(
            'Exclude tags',
            <PickMany label="Exclude tags" none="No tags" options={tagOptions} values={search.without ?? []} onChange={(next) => setSearch({ without: next.length === 0 ? undefined : next })} />,
          )}
          {filter(
            'Runtime',
            <Select inline aria-label="Runtime" options={RUNTIME_OPTIONS} value={search.runtime ?? ALL} onChange={(runtime) => setSearch({ runtime: runtime === ALL ? undefined : runtime })} />,
          )}
        </div>
      </div>
      <div className="flex min-h-7 flex-wrap items-center justify-between gap-2">
        <PageCount page={page} size={PAGE} count={count} noun={['flag', 'flags']} />
        <FlagBulkBar
          selected={selected}
          onSelect={setSelected}
          keyOf={(id) => {
            const pages = queryClient.getQueriesData<Page<FeatureFlag>>({ queryKey: [...flagsKey(teamId), 'list'] })
            const found = pages.flatMap(([, data]) => data?.results ?? []).find((flag) => flag.id === id)
            return found?.key ?? `Flag ${id}`
          }}
          query={query}
          count={count}
          pageSize={PAGE}
          isArchive={search.state === 'archived'}
        />
      </div>
      <Panel flush>
        <DataTable
          label="Feature flags"
          columns={columns.map((column) => ({ ...column, cellStyle }))}
          rows={flags.data?.results}
          rowKey={(flag) => flag.id}
          rowLink={(flag) =>
            linkOptions({
              to: '/project/$teamId/feature_flags/$flagId',
              params: { teamId, flagId: String(flag.id) },
              search: {},
            })
          }
          rowMenu={actions.menu}
          // Deleted ones are brought back one at a time.
          {...(search.state !== 'deleted' && { selection: { selected, onChange: setSelected } })}
          error={flags.error}
          onRetry={() => void flags.refetch()}
          sort={toSort(search.order)}
          onSortChange={({ column, descending }) =>
            setSearch({ order: ORDERS.find((order) => order === `${descending ? '-' : ''}${column}`) })
          }
          empty={
            <p className="px-4 py-6 text-muted">
              {isFiltered ? (
                <>
                  No feature flags match your filters.{' '}
                  <Button size="sm" onClick={clear}>
                    Clear filters
                  </Button>
                </>
              ) : (
                'No feature flags yet. Create one to get started.'
              )}
            </p>
          }
        />
        <Pager page={page} size={PAGE} count={count} noun={['flag', 'flags']} onChange={(next) => setSearch({ page: next === 1 ? undefined : next })} />
      </Panel>
      {actions.dialogs}
    </div>
  )
}

export function FlagTypes({ flag }: { flag: FeatureFlag }) {
  const labels = [
    flag.is_remote_configuration && 'Remote config',
    flag.experiment_set_metadata.length > 0 && 'Experiment',
    variantsOf(flag.filters).length > 0 && 'Multiple variants',
    flag.features.length > 0 && 'Early access',
  ].filter((label) => label !== false)
  return (
    <span className="flex flex-wrap gap-1">
      {(labels.length > 0 ? labels : ['Boolean']).map((label) => (
        <Badge key={label}>{label}</Badge>
      ))}
    </span>
  )
}

function Rollout({ flag, audienceOf }: { flag: FeatureFlag; audienceOf: (index: number | null) => string }) {
  if (flag.broken) return <Badge tone="danger">Cannot be read</Badge>
  const text = describeRollout(flag, audienceOf)
  const conditions = flag.filters?.groups ?? []
  const [only] = conditions
  const isOneGroup = conditions.length === 1 && only !== undefined && only.properties.length > 0 && only.rollout_percentage !== 0
  const variants = variantsOf(flag.filters)
  return (
    <span className="flex flex-col items-start gap-1">
      {isOneGroup ? (
        <Tooltip content={audienceOf(groupOf(only, flag.filters?.aggregation_group_type_index ?? null))}>
          <span className="line-clamp-2">
            {only.rollout_percentage ?? 100}% of {only.properties.map(describeFilter).join(' and ')}
          </span>
        </Tooltip>
      ) : text.startsWith('100% of') ? (
        <Badge tone="info">{text}</Badge>
      ) : (
        <span className="line-clamp-2">{text}</span>
      )}
      {variants.length > 0 && (
        <span className="flex flex-wrap gap-1">
          {variants.map(({ key, rollout_percentage: share }) => (
            <Badge key={key}>
              {key}: {share}%
            </Badge>
          ))}
        </span>
      )}
    </span>
  )
}
