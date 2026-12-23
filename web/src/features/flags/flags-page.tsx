import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi, linkOptions, useNavigate } from '@tanstack/react-router'
import { Archive, Copy, Flag, MoreHorizontal, Pencil, Plus, Search, Trash2, Undo2 } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { usePages } from '@/api/pages'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton, LinkButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { Menu, MenuItem, MenuLink } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { type Column, DataTable, type Sort } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { useSettled } from '@/lib/use-settled'

import { type FeatureFlag, type FlagChange, flagsKey, flagsPath, updateFlag } from './api'
import { describeRollout, kindOf, variantsOf } from './model'
import { type FlagsSearch, ORDERS } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/feature_flags')

const ALL = 'all'
const STATE_OPTIONS = [
  { value: ALL, label: 'All states' },
  { value: 'on', label: 'On' },
  { value: 'off', label: 'Off' },
  { value: 'stale', label: 'Stale', description: 'On for over 30 days, with the same result for everybody' },
  { value: 'archived', label: 'Archived' },
  { value: 'deleted', label: 'Deleted' },
] as const
const TYPE_OPTIONS = [
  { value: ALL, label: 'All types' },
  { value: 'boolean', label: 'On or off' },
  { value: 'multivariant', label: 'Variants' },
  { value: 'experiment', label: 'Used by an experiment' },
  { value: 'remote_config', label: 'Remote config' },
] as const

const toQuery = ({ search, state, type, tag, order }: FlagsSearch) => ({
  search,
  type,
  order,
  active: state === 'on' ? 'true' : state === 'off' ? 'false' : state === 'stale' ? 'STALE' : undefined,
  archived: state === 'archived' ? true : undefined,
  deleted: state === 'deleted' ? true : undefined,
  tags: tag === undefined ? undefined : JSON.stringify([tag]),
})

function toSort(order: FlagsSearch['order']): Sort {
  const name = order ?? '-created_at'
  return { column: name.replace('-', ''), descending: name.startsWith('-') }
}

export function FlagsPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim())
  const setSearch = (next: FlagsSearch) =>
    void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  useEffect(() => {
    void navigate({ search: (before) => ({ ...before, search: settled === '' ? undefined : settled }), replace: true })
  }, [settled, navigate])

  const query = toQuery(search)
  const flags = usePages<FeatureFlag>([...flagsKey(teamId), 'list', query], flagsPath(teamId), query)
  const isFiltered = Object.entries(search).some(([name, value]) => name !== 'order' && value !== undefined)

  const columns: Column<FeatureFlag>[] = [
    {
      id: 'key',
      header: 'Flag',
      sortValue: (flag) => flag.key,
      cell: (flag) => (
        <span className="flex min-w-0 flex-col">
          <span className="font-mono text-xs font-medium wrap-anywhere">{flag.key}</span>
          {flag.name && <span className="line-clamp-1 text-xs text-muted">{flag.name}</span>}
        </span>
      ),
    },
    { id: 'active', header: 'State', cell: (flag) => <ActiveSwitch flag={flag} /> },
    {
      id: 'rollout',
      header: 'Released to',
      belowOnPhone: true,
      cell: (flag) =>
        flag.broken ? <Badge tone="danger">Broken</Badge> : <span className="line-clamp-2">{describeRollout(flag)}</span>,
    },
    { id: 'type', header: 'Type', belowOnPhone: true, cell: (flag) => <FlagType flag={flag} /> },
    {
      id: 'tags',
      header: 'Tags',
      belowOnPhone: true,
      cell: (flag) => (
        <span className="flex flex-wrap gap-1">
          {flag.tags.length === 0 && '–'}
          {flag.tags.map((tag) => (
            <Button key={tag} size="sm" variant="ghost" onClick={() => setSearch({ tag })}>
              {tag}
            </Button>
          ))}
        </span>
      ),
    },
    {
      id: 'created_at',
      header: 'Created',
      belowOnPhone: true,
      sortValue: (flag) => flag.created_at,
      cell: (flag) => <TimeAgo value={flag.created_at} />,
    },
    { id: 'actions', header: 'Actions', hideHeader: true, align: 'right', cell: (flag) => <FlagMenu flag={flag} /> },
  ]

  return (
    <>
      <PageHeader
        title="Feature flags"
        description="Turn features on for some people, and off again without a release."
        actions={<NewFlag />}
      />
      <Panel flush>
        <div className="flex flex-wrap items-center gap-2 border-b border-line p-3" role="search">
          <div className="min-w-48 flex-1">
            <Input
              type="search"
              aria-label="Search flags"
              placeholder="Search by key or description"
              value={text}
              onValueChange={setText}
            />
          </div>
          <Select
            inline
            aria-label="State"
            options={STATE_OPTIONS}
            value={search.state ?? ALL}
            onChange={(state) => setSearch({ state: state === ALL ? undefined : state })}
          />
          <Select
            inline
            aria-label="Type"
            options={TYPE_OPTIONS}
            value={search.type ?? ALL}
            onChange={(type) => setSearch({ type: type === ALL ? undefined : type })}
          />
          {search.tag !== undefined && (
            <Button size="sm" onClick={() => setSearch({ tag: undefined })}>
              Tag: {search.tag} ×<span className="sr-only">Remove this filter</span>
            </Button>
          )}
        </div>
        <DataTable
          label="Feature flags"
          columns={columns}
          rows={flags.rows}
          rowKey={(flag) => flag.id}
          rowLink={(flag) =>
            linkOptions({ to: '/project/$teamId/feature_flags/$flagId', params: { teamId, flagId: String(flag.id) } })
          }
          error={flags.error}
          onRetry={flags.refetch}
          more={flags.more}
          sort={toSort(search.order)}
          onSortChange={({ column, descending }) =>
            setSearch({ order: ORDERS.find((order) => order === `${descending ? '-' : ''}${column}`) })
          }
          empty={
            isFiltered ? (
              <EmptyState
                icon={<Search size={20} aria-hidden />}
                title="No flag fits"
                action={
                  <Button
                    onClick={() => {
                      setText('')
                      setSearch({ search: undefined, state: undefined, type: undefined, tag: undefined })
                    }}
                  >
                    Show all flags
                  </Button>
                }
              />
            ) : (
              <EmptyState icon={<Flag size={20} aria-hidden />} title="No feature flags yet">
                A flag decides who sees a feature. Start with a few people, watch what happens, and then release it to
                everybody.
              </EmptyState>
            )
          }
        />
      </Panel>
    </>
  )
}

function NewFlag() {
  return (
    <LinkButton
      variant="primary"
      icon={<Plus size={14} aria-hidden />}
      to="/project/$teamId/feature_flags/new"
      params={{ teamId: useTeamId() }}
    >
      New flag
    </LinkButton>
  )
}

export function FlagType({ flag }: { flag: FeatureFlag }) {
  const kind = kindOf(flag)
  const label =
    kind === 'config' ? 'Remote config' : kind === 'variants' ? `${variantsOf(flag.filters).length} variants` : 'On or off'
  return (
    <span className="flex flex-wrap items-center gap-1">
      {label}
      {flag.experiment_set_metadata.length > 0 && <Badge tone="info">Experiment</Badge>}
      {flag.features.length > 0 && <Badge tone="info">Early access</Badge>}
    </span>
  )
}

/** Changes a flag and brings all lists and pages that show it up to date. */
export function useFlagChange() {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: ({ id, change }: { id: number; change: FlagChange }) => updateFlag(teamId, id, change),
    onSettled: () => queryClient.invalidateQueries({ queryKey: flagsKey(teamId) }),
  })
}

/** Turning a flag off or on reaches everybody at once, so it is asked for first. */
export function ActiveSwitch({ flag }: { flag: FeatureFlag }) {
  const [asking, setAsking] = useState(false)
  const change = useFlagChange()
  if (flag.deleted) return <Badge>Deleted</Badge>
  if (flag.archived) return <Badge>Archived</Badge>
  const verb = flag.active ? 'Turn off' : 'Turn on'
  return (
    // Above the link of the row.
    <div className="relative z-1 flex w-fit items-center gap-2">
      <Switch
        label={
          <>
            {flag.active ? 'On' : 'Off'}
            <span className="sr-only">: {flag.key}</span>
          </>
        }
        checked={flag.active}
        disabled={!flag.can_edit}
        onChange={() => {
          change.reset()
          setAsking(true)
        }}
      />
      {flag.status === 'STALE' && <Badge tone="warning">Stale</Badge>}
      <ConfirmDialog
        open={asking}
        onOpenChange={setAsking}
        title={`${verb} ${flag.key}?`}
        confirmLabel={verb}
        pending={change.isPending}
        error={change.error}
        onConfirm={() =>
          change.mutate(
            { id: flag.id, change: { active: !flag.active } },
            {
              onSuccess: () => {
                setAsking(false)
                toast.success(`${flag.key} is ${flag.active ? 'off' : 'on'}`)
              },
            },
          )
        }
      >
        {flag.active
          ? 'Nobody gets this feature any more, as soon as their app asks again.'
          : `Released to: ${describeRollout(flag)}. They get it as soon as their app asks again.`}
      </ConfirmDialog>
    </div>
  )
}

export function FlagMenu({ flag, onDeleted }: { flag: FeatureFlag; onDeleted?: () => void }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const change = useFlagChange()
  const [deleting, setDeleting] = useState(false)
  const quick = (next: FlagChange, done: string) =>
    change.mutate(
      { id: flag.id, change: next },
      { onSuccess: () => toast.success(done), onError: (error) => toast.error('That did not work', error.message) },
    )
  const params = { teamId, flagId: String(flag.id) }
  return (
    <>
      <Menu
        align="end"
        trigger={<IconButton label={`More for ${flag.key}`} size="sm" icon={<MoreHorizontal size={14} aria-hidden />} />}
      >
        {flag.deleted ? (
          <MenuItem icon={<Undo2 size={14} aria-hidden />} onSelect={() => quick({ deleted: false }, 'Flag restored')}>
            Restore
          </MenuItem>
        ) : (
          <>
            <MenuLink link={{ to: '/project/$teamId/feature_flags/$flagId/edit', params }} icon={<Pencil size={14} aria-hidden />}>
              Edit
            </MenuLink>
            <MenuItem
              icon={<Copy size={14} aria-hidden />}
              onSelect={() =>
                void navigate({ to: '/project/$teamId/feature_flags/new', params: { teamId }, search: { from: flag.id } })
              }
            >
              Duplicate
            </MenuItem>
            <MenuItem
              icon={<Archive size={14} aria-hidden />}
              onSelect={() =>
                flag.archived
                  ? quick({ archived: false }, 'Flag is back in the list')
                  : quick({ archived: true, active: false }, 'Flag archived and turned off')
              }
            >
              {flag.archived ? 'Unarchive' : flag.active ? 'Turn off and archive' : 'Archive'}
            </MenuItem>
            <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setDeleting(true)}>
              Delete
            </MenuItem>
          </>
        )}
      </Menu>
      <ConfirmDialog
        open={deleting}
        onOpenChange={(open) => {
          setDeleting(open)
          change.reset()
        }}
        title={`Delete ${flag.key}?`}
        confirmLabel="Delete flag"
        pending={change.isPending}
        error={change.error}
        onConfirm={() =>
          change.mutate(
            { id: flag.id, change: { deleted: true } },
            {
              onSuccess: () => {
                setDeleting(false)
                toast.success('Flag deleted', 'You find it in the list under “Deleted”.')
                onDeleted?.()
              },
            },
          )
        }
      >
        Apps that ask for it get no answer, which most of them take as “off”. You can restore it later.
      </ConfirmDialog>
    </>
  )
}
