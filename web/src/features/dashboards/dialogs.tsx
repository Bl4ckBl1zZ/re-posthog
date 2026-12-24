import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { Check, Plus } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Badge } from '@/components/badge'
import { Menu, MenuItem } from '@/components/menu'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { newInsightLink } from '@/features/insights/links'
import { defaultQuery, type InsightKind } from '@/features/insights/query'
import { useSettled } from '@/lib/use-settled'

import {
  copyDashboardToProject,
  dashboardsKey,
  dashboardsQuery,
  type DashboardSummary,
  deletedDashboardsQuery,
  insightsQuery,
  type InsightSummary,
  restoreDashboards,
  type TileButton,
  type TileInsight,
} from './api'
import { insightName, kindOf } from './names'
import { useCreate } from './new-dashboard'
import { useOtherProjects } from './templates-dialog'

interface OpenProps {
  open: boolean
  onClose: () => void
}

export function DuplicateDialog({ dashboard, open, onClose }: OpenProps & { dashboard: Pick<DashboardSummary, 'id' | 'name'> }) {
  const [deep, setDeep] = useState(false)
  const create = useCreate(onClose)
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Duplicate dashboard">
      <Form<{ name: string }>
        error={create.error}
        onSubmit={({ name }) => create.mutate({ name, use_dashboard: dashboard.id, duplicate_tiles: deep })}
      >
        <TextField label="Name" name="name" required maxLength={400} defaultValue={`${dashboard.name} (copy)`} />
        <Switch
          label="Copy the insights too"
          hint="Without this both dashboards show the same insights, and a change to one is seen on both."
          checked={deep}
          onChange={setDeep}
        />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={create.isPending}>
            Duplicate
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

interface DeleteDialogProps extends OpenProps {
  dashboards: readonly Pick<DashboardSummary, 'id' | 'name'>[]
  pending: boolean
  error: Error | null
  onConfirm: (withInsights: boolean) => void
}

/** The same for one and for many. */
export function DeleteDialog({ open, onClose, dashboards, pending, error, onConfirm }: DeleteDialogProps) {
  const [withInsights, setWithInsights] = useState('no')
  const [first] = dashboards
  const isOne = dashboards.length === 1
  const names = dashboards.slice(0, 5).map(({ name }) => name || 'Untitled')
  return (
    <ConfirmDialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title={isOne ? `Delete ${first?.name || 'this dashboard'}?` : `Delete ${dashboards.length} dashboards?`}
      confirmLabel={isOne ? 'Delete dashboard' : `Delete ${dashboards.length} dashboards`}
      pending={pending}
      error={error}
      onConfirm={() => onConfirm(withInsights === 'yes')}
    >
      <div className="flex flex-col gap-3">
        {!isOne && (
          <p className="wrap-anywhere">
            {names.join(', ')}
            {dashboards.length > names.length && ` and ${dashboards.length - names.length} more`}
          </p>
        )}
        <p>Links to {isOne ? 'it' : 'them'} stop working. For 24 hours you can bring {isOne ? 'it' : 'them'} back in the list of dashboards.</p>
        <Select
          aria-label={isOne ? 'Insights on it' : 'Insights on them'}
          value={withInsights}
          onChange={setWithInsights}
          options={[
            { value: 'no', label: isOne ? 'Keep its insights' : 'Keep their insights' },
            { value: 'yes', label: 'Delete insights that are on no other dashboard' },
          ]}
        />
      </div>
    </ConfirmDialog>
  )
}

/** After a deletion: a way back at once, and the lists as they are now. */
export function useRestore() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const restore = useMutation({
    mutationFn: (ids: readonly number[]) => restoreDashboards(teamId, ids),
    onSuccess: (_, ids) => void toast.success(ids.length === 1 ? 'The dashboard is back' : `${ids.length} dashboards are back`),
    onError: (error) => void toast.error('This could not be brought back', error.message),
    onSettled: () =>
      Promise.all([client.invalidateQueries({ queryKey: dashboardsKey(teamId) }), client.invalidateQueries({ queryKey: ['insights', teamId] })]),
  })
  return restore
}

export function DeletedDialog({ open, onClose }: OpenProps) {
  const teamId = useTeamId()
  const deleted = useQuery({ ...deletedDashboardsQuery(teamId), enabled: open })
  const restore = useRestore()
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title="Deleted dashboards"
      description="Those of the last 24 hours. Insights that were deleted with one come back too."
    >
      <DataTable
        label="Deleted dashboards"
        rows={deleted.data?.results}
        rowKey={({ id }) => id}
        error={deleted.error}
        onRetry={() => void deleted.refetch()}
        empty={<EmptyState title="Nothing was deleted">Not in the last 24 hours.</EmptyState>}
        columns={[
          { id: 'name', header: 'Name', cell: ({ name }) => <span className="font-medium wrap-anywhere">{name || 'Untitled'}</span> },
          { id: 'deleted_at', header: 'Deleted', cell: ({ deleted_at }) => <TimeAgo value={deleted_at ?? null} /> },
          {
            id: 'restore',
            header: 'Actions',
            hideHeader: true,
            align: 'right',
            cell: ({ id, name }) => (
              <Button
                size="sm"
                aria-label={`Bring back ${name || 'Untitled'}`}
                loading={restore.isPending && restore.variables[0] === id}
                disabled={restore.isPending}
                onClick={() => restore.mutate([id])}
              >
                Bring back
              </Button>
            ),
          },
        ]}
      />
    </Dialog>
  )
}

interface ButtonDialogProps extends OpenProps {
  /** `null` for a new one. */
  button: TileButton | null
  pending: boolean
  error: Error | null
  onSave: (button: TileButton) => void
}

export function ButtonDialog({ button, pending, error, onSave, open, onClose }: ButtonDialogProps) {
  const [placement, setPlacement] = useState(button?.placement ?? 'left')
  const [style, setStyle] = useState(button?.style ?? 'primary')
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title={button ? 'Edit button' : 'Add button'}>
      <Form<{ text: string; url: string }> error={error} onSubmit={({ text, url }) => onSave({ text, url, placement, style })}>
        <TextField label="Text" name="text" required maxLength={200} defaultValue={button?.text ?? ''} />
        <TextField
          label="Address"
          name="url"
          required
          maxLength={2000}
          defaultValue={button?.url ?? ''}
          placeholder="https://…"
          hint="A web address, or a path of this site that starts with /."
        />
        <Field label="Look">
          <Select
            value={style}
            onChange={setStyle}
            options={[
              { value: 'primary', label: 'Filled' },
              { value: 'secondary', label: 'Outlined' },
            ]}
          />
        </Field>
        <Field label="Side">
          <Select
            value={placement}
            onChange={setPlacement}
            options={[
              { value: 'left', label: 'Left' },
              { value: 'right', label: 'Right' },
            ]}
          />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={pending}>
            {button ? 'Save' : 'Add button'}
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

interface GroupDialogProps extends OpenProps {
  /** `null` for a new one. */
  title: string | null
  pending: boolean
  error: Error | null
  onSave: (title: string) => void
}

export function GroupDialog({ title, pending, error, onSave, open, onClose }: GroupDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title={title === null ? 'New group' : 'Rename group'}>
      <Form<{ title: string }> error={error} onSubmit={({ title: next }) => onSave(next.trim())}>
        <TextField label="Name" name="title" required maxLength={200} defaultValue={title ?? ''} />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={pending}>
            {title === null ? 'Add group' : 'Save'}
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

const NEW_KINDS: { label: string; kind: InsightKind | 'sql' }[] = [
  { label: 'Trend', kind: 'TrendsQuery' },
  { label: 'Funnel', kind: 'FunnelsQuery' },
  { label: 'Retention', kind: 'RetentionQuery' },
]
const MORE_KINDS: typeof NEW_KINDS = [
  { label: 'Paths', kind: 'PathsQuery' },
  { label: 'Stickiness', kind: 'StickinessQuery' },
  { label: 'Lifecycle', kind: 'LifecycleQuery' },
  { label: 'SQL', kind: 'sql' },
]

interface AddInsightDialogProps extends OpenProps {
  dashboardId: number
  present: ReadonlySet<number>
  onAdd: (insight: InsightSummary) => void
  onRemove: (insight: InsightSummary) => void
  pending: boolean
}

/** Puts insights on a dashboard: a new one, or those that are there already. */
export function AddInsightDialog({ open, onClose, dashboardId, present, onAdd, onRemove, pending }: AddInsightDialogProps) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [search, setSearch] = useState('')
  const insights = useQuery({ ...insightsQuery(teamId, useSettled(search.trim())), enabled: open })
  const make = (kind: InsightKind | 'sql') => {
    const query = kind === 'sql' ? { kind: 'HogQLQuery', query: '' } : defaultQuery(kind)
    onClose()
    void navigate({ href: newInsightLink(teamId, query, { dashboard: dashboardId }) })
  }
  return (
    <Dialog open={open} size="lg" onOpenChange={(next) => !next && onClose()} title="Add insight to dashboard">
      <div className="flex flex-col gap-4">
        <section aria-label="Create a new insight" className="flex flex-wrap items-center gap-2 rounded-lg border border-line bg-sunken p-3">
          <div className="min-w-48 flex-1">
            <h3 className="font-medium">Create a new insight</h3>
            <p className="text-muted">Once it is saved, it is on this dashboard.</p>
          </div>
          {NEW_KINDS.map(({ label, kind }) => (
            <Button key={kind} onClick={() => make(kind)}>
              {label}
            </Button>
          ))}
          <Menu align="end" trigger={<Button>More</Button>}>
            {MORE_KINDS.map(({ label, kind }) => (
              <MenuItem key={kind} onSelect={() => make(kind)}>
                {label}
              </MenuItem>
            ))}
          </Menu>
        </section>
        <TextField label="Search insights" value={search} onValueChange={setSearch} placeholder="Name, description or tag" />
        <DataTable<InsightSummary>
          label="Saved insights"
          rows={insights.data?.results}
          rowKey={({ id }) => id}
          error={insights.error}
          onRetry={() => void insights.refetch()}
          empty={<EmptyState title="No insights found">{search.trim() === '' ? 'Create the first one above.' : 'Try another word, or create it above.'}</EmptyState>}
          columns={[
            {
              id: 'name',
              header: 'Name',
              cell: (insight) => (
                <span className="flex flex-col">
                  <span className="font-medium wrap-anywhere">{insightName(insight)}</span>
                  {insight.description && <span className="line-clamp-2 text-muted">{insight.description}</span>}
                </span>
              ),
            },
            { id: 'kind', header: 'Type', belowOnPhone: true, cell: ({ query }) => <Badge>{kindOf(query)}</Badge> },
            { id: 'changed', header: 'Last changed', belowOnPhone: true, cell: ({ last_modified_at }) => <TimeAgo value={last_modified_at} /> },
            {
              id: 'add',
              header: 'Actions',
              hideHeader: true,
              align: 'right',
              cell: (insight) =>
                present.has(insight.id) ? (
                  <Button size="sm" aria-label={`Remove ${insightName(insight)}`} icon={<Check size={14} aria-hidden />} disabled={pending} onClick={() => onRemove(insight)}>
                    Added
                  </Button>
                ) : (
                  <Button size="sm" aria-label={`Add ${insightName(insight)}`} icon={<Plus size={14} aria-hidden />} disabled={pending} onClick={() => onAdd(insight)}>
                    Add
                  </Button>
                ),
            },
          ]}
        />
      </div>
    </Dialog>
  )
}

interface RenameTileDialogProps {
  insight: TileInsight
  pending: boolean
  error: Error | null
  onSave: (change: { name?: string; description?: string }) => void
  onClose: () => void
}

/** The name of the insight itself, so it is the same everywhere. */
export function RenameTileDialog({ insight, pending, error, onSave, onClose }: RenameTileDialogProps) {
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title="Rename insight" description="The insight has this name everywhere, also on other dashboards.">
      <Form<{ name: string; description: string }>
        error={error}
        onSubmit={({ name, description }) => {
          const change = { ...(name !== insight.name && { name }), ...(description !== insight.description && { description }) }
          if (Object.keys(change).length === 0) onClose()
          else onSave(change)
        }}
      >
        <TextField label="Name" name="name" autoFocus maxLength={400} defaultValue={insight.name} placeholder={insightName(insight)} />
        <Field label="Description" name="description">
          <TextArea defaultValue={insight.description} rows={3} />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={pending}>
            Save
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

interface DeleteInsightDialogProps {
  insight: TileInsight
  /** The one that is open, which needs no word. */
  dashboardId: number
  pending: boolean
  error: Error | null
  onConfirm: () => void
  onClose: () => void
}

/** Deletes the insight of a tile, and says where else it is shown. */
export function DeleteInsightDialog({ insight, dashboardId, pending, error, onConfirm, onClose }: DeleteInsightDialogProps) {
  const others = (insight.dashboard_tiles ?? []).filter((tile) => tile.dashboard_id !== dashboardId)
  const { data } = useQuery({ ...dashboardsQuery(useTeamId()), enabled: others.length > 0 })
  const nameOf = (id: number) => data?.results.find((item) => item.id === id)?.name || `dashboard ${id}`
  return (
    <ConfirmDialog
      open
      onOpenChange={(open) => !open && onClose()}
      title="Delete insight everywhere?"
      confirmLabel="Delete insight"
      pending={pending}
      error={error}
      onConfirm={onConfirm}
    >
      <p>{insightName(insight)} is deleted, not only taken off this dashboard.</p>
      {others.length > 0 && (
        <>
          <p className="mt-2">It disappears from these dashboards too:</p>
          <ul className="list-disc pl-5">
            {others.map(({ id, dashboard_id }) => (
              <li key={id} className="wrap-anywhere">
                {nameOf(dashboard_id)}
              </li>
            ))}
          </ul>
        </>
      )}
    </ConfirmDialog>
  )
}

/** Makes the same dashboard in another project. */
export function CopyToProjectDialog({ dashboard, onClose }: { dashboard: Pick<DashboardSummary, 'id' | 'name'>; onClose: () => void }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const projects = useOtherProjects()
  const [target, setTarget] = useState<string | null>(null)
  const copy = useMutation({
    mutationFn: (to: number) => copyDashboardToProject(teamId, dashboard.id, to),
    onSuccess: async ({ id }, to) => {
      onClose()
      toast.success('The dashboard was copied', 'This is the new one, in the other project.')
      await navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId: to, dashboardId: id } })
    },
  })
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title="Copy to another project" description={`Copies ${dashboard.name || 'this dashboard'} with its insights, texts and lists.`}>
      <Form error={copy.error} onSubmit={() => target !== null && copy.mutate(Number(target))}>
        <Field label="Project">
          <Combobox options={projects} value={target} onChange={setTarget} />
        </Field>
        <p className="text-muted">Cohorts and actions belong to a project. Insights that use them have to be changed there.</p>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={target === null} loading={copy.isPending}>
            Copy
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

interface PickDashboardDialogProps extends OpenProps {
  title: string
  /** One that cannot be chosen. */
  without: number | null
  action: string
  pending: boolean
  error: Error | null
  onPick: (dashboard: { id: number; name: string }) => void
}

/** For moving or copying a tile. */
export function PickDashboardDialog({ title, without, action, pending, error, onPick, open, onClose }: PickDashboardDialogProps) {
  const dashboards = useQuery({ ...dashboardsQuery(useTeamId()), enabled: open })
  const [chosen, setChosen] = useState<string | null>(null)
  const options = (dashboards.data?.results ?? [])
    .filter(({ id }) => id !== without)
    .map(({ id, name }) => ({ value: String(id), label: name || 'Untitled' }))
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title={title} size="sm">
      <Form error={error ?? dashboards.error} onSubmit={() => {
        const picked = dashboards.data?.results.find(({ id }) => String(id) === chosen)
        if (picked) onPick({ id: picked.id, name: picked.name })
      }}>
        <Field label="Dashboard">
          <Combobox options={options} value={chosen} onChange={setChosen} />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={chosen === null} loading={pending}>
            {action}
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
