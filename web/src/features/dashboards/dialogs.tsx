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
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { useSettled } from '@/lib/use-settled'

import {
  createDashboard,
  type Dashboard,
  dashboardsKey,
  dashboardsQuery,
  deletedDashboardsQuery,
  type DashboardSummary,
  type DashboardTemplate,
  insightsQuery,
  type InsightSummary,
  type NewDashboard,
  restoreDashboards,
  templatesQuery,
  type TileButton,
} from './api'
import { insightName, kindOf } from './names'

interface OpenProps {
  open: boolean
  onClose: () => void
}

/** Makes a dashboard and goes to it. */
function useCreate(onDone: () => void) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  return useMutation({
    mutationFn: (body: NewDashboard) => createDashboard(teamId, body),
    onSuccess: async ({ id }) => {
      void client.invalidateQueries({ queryKey: dashboardsKey(teamId) })
      onDone()
      await navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId, dashboardId: id } })
    },
  })
}

const BLANK = 'blank'

export function NewDashboardDialog({ open, onClose }: OpenProps) {
  const teamId = useTeamId()
  const templates = useQuery({ ...templatesQuery(teamId), enabled: open })
  const [chosen, setChosen] = useState(BLANK)
  const create = useCreate(onClose)
  const template = templates.data?.results.find(({ id }) => id === chosen)
  const variables = template?.variables ?? []
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="New dashboard">
      <Form<Record<string, string>>
        error={create.error}
        onSubmit={({ name = '', template: _, ...events }) => {
          if (!template) return create.mutate({ name })
          const picked = variables.flatMap(({ id }) => {
            const event = events[`event ${id}`]?.trim()
            return event ? [[id, { kind: 'EventsNode', event, name: event, math: 'dau' }] as const] : []
          })
          create.mutate({
            ...(name !== '' && { name }),
            use_template: template.id,
            template_variables: Object.fromEntries(picked),
          })
        }}
      >
        {templates.error && <ErrorState error={templates.error} onRetry={() => void templates.refetch()} />}
        <RadioGroup
          label="Start with"
          name="template"
          value={chosen}
          onChange={setChosen}
          options={[
            { value: BLANK, label: 'An empty dashboard' },
            ...(templates.data?.results ?? []).map(({ id, template_name, dashboard_description }: DashboardTemplate) => ({
              value: id,
              label: template_name,
              hint: dashboard_description,
            })),
          ]}
        />
        {variables.map(({ id, name, description, default: usual }) => (
          <TextField
            key={`${chosen} ${id}`}
            label={`Event: ${name}`}
            name={`event ${id}`}
            defaultValue={usual?.event ?? ''}
            hint={description}
          />
        ))}
        <TextField
          key={chosen}
          label="Name"
          name="name"
          required
          maxLength={400}
          defaultValue={template?.template_name ?? ''}
        />
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={create.isPending}>
            Create dashboard
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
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

/** Comma-separated names, as the server keeps them. */
const toTags = (text: string) => [...new Set(text.split(',').map((tag) => tag.trim().toLowerCase()))].filter((tag) => tag !== '')

interface DetailsDialogProps extends OpenProps {
  dashboard: Dashboard
  pending: boolean
  error: Error | null
  onSave: (change: { name?: string; description?: string; tags?: string[] }) => void
}

export function DetailsDialog({ dashboard, pending, error, onSave, open, onClose }: DetailsDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Name, description and tags">
      <Form<{ name: string; description: string; tags: string }>
        error={error}
        onSubmit={({ name, description, tags }) => {
          const next = toTags(tags)
          // Only what was changed, or the edits of a colleague are undone.
          onSave({
            ...(name !== dashboard.name && { name }),
            ...(description !== dashboard.description && { description }),
            ...(next.join() !== dashboard.tags.join() && { tags: next }),
          })
        }}
      >
        <TextField label="Name" name="name" required maxLength={400} defaultValue={dashboard.name} />
        <Field label="Description" name="description">
          <TextArea defaultValue={dashboard.description} rows={3} />
        </Field>
        <TextField label="Tags" name="tags" defaultValue={dashboard.tags.join(', ')} hint="With commas between them." />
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

interface TextDialogProps extends OpenProps {
  body: string
  isNew: boolean
  pending: boolean
  error: Error | null
  onSave: (body: string) => void
}

export function TextDialog({ body, isNew, pending, error, onSave, open, onClose }: TextDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title={isNew ? 'Add text' : 'Edit text'}>
      <Form<{ body: string }> error={error} onSubmit={({ body: next }) => onSave(next)}>
        <Field label="Text" name="body" hint="Markdown: # heading, **bold**, *italic*, - list, [link](https://…)">
          <TextArea defaultValue={body} rows={8} required maxLength={4000} />
        </Field>
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={pending}>
            {isNew ? 'Add text' : 'Save'}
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

interface AddInsightDialogProps extends OpenProps {
  present: ReadonlySet<number>
  onAdd: (insight: InsightSummary) => void
  pending: boolean
}

export function AddInsightDialog({ open, onClose, present, onAdd, pending }: AddInsightDialogProps) {
  const teamId = useTeamId()
  const [search, setSearch] = useState('')
  const insights = useQuery({ ...insightsQuery(teamId, useSettled(search.trim())), enabled: open })
  const rows = insights.data?.results
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="Add an insight">
      <div className="flex flex-col gap-3">
        <TextField label="Search insights" value={search} onValueChange={setSearch} />
        {insights.error ? (
          <ErrorState error={insights.error} onRetry={() => void insights.refetch()} />
        ) : !rows ? (
          <LoadingState />
        ) : rows.length === 0 ? (
          <EmptyState title="No insights found">Make one under Insights first, then add it here.</EmptyState>
        ) : (
          <ul className="flex flex-col rounded-md border border-line">
            {rows.map((insight) => {
              const name = insightName(insight)
              return (
                <li key={insight.id} className="flex items-center gap-2 border-b border-line px-3 py-1.5 last:border-0">
                  <span className="min-w-0 flex-1 truncate" title={name}>
                    {name}
                  </span>
                  <Badge>{kindOf(insight.query)}</Badge>
                  {present.has(insight.id) ? (
                    <span className="flex h-7 items-center gap-1 px-2 text-xs text-muted">
                      <Check size={14} aria-hidden /> Added
                    </span>
                  ) : (
                    <Button
                      size="sm"
                      aria-label={`Add ${name}`}
                      icon={<Plus size={14} aria-hidden />}
                      disabled={pending}
                      onClick={() => onAdd(insight)}
                    >
                      Add
                    </Button>
                  )}
                </li>
              )
            })}
          </ul>
        )}
      </div>
    </Dialog>
  )
}

interface PickDashboardDialogProps extends OpenProps {
  title: string
  without: number
  action: string
  pending: boolean
  error: Error | null
  onPick: (id: number) => void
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
      <Form error={error ?? dashboards.error} onSubmit={() => chosen !== null && onPick(Number(chosen))}>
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
