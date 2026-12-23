import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { type Page, projectPath, request } from '@/api/request'
import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { SidePanel } from '@/components/side-panel'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { TimeAgo } from '@/components/time'

import { historyQuery, type Insight, type InsightChanges } from './api'

interface DetailsDialogProps {
  open: boolean
  onClose: () => void
  title: string
  /** What is used when no name is given. */
  placeholder: string
  insight: Pick<Insight, 'name' | 'description' | 'tags'> | null
  onSave: (details: InsightChanges) => void
  isSaving: boolean
  error: Error | null
}

/** Name, description and tags. */
export function DetailsDialog({ open, onClose, title, ...props }: DetailsDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title={title}>
      <DetailsForm onClose={onClose} {...props} />
    </Dialog>
  )
}

function DetailsForm({ onClose, placeholder, insight, onSave, isSaving, error }: Omit<DetailsDialogProps, 'open' | 'title'>) {
  const [name, setName] = useState(insight?.name ?? '')
  const [description, setDescription] = useState(insight?.description ?? '')
  const [tags, setTags] = useState(insight?.tags ?? [])
  const save = () => {
    // Only what was touched, so that nobody else's change is undone.
    const isNew = insight === null
    onSave({
      ...((isNew || name !== insight.name) && { name }),
      ...((isNew || description !== insight.description) && { description }),
      ...((isNew || tags.join('\n') !== insight.tags.join('\n')) && { tags }),
    })
  }
  return (
    <Form onSubmit={save} error={error}>
      <TextField label="Name" name="name" maxLength={400} placeholder={placeholder} value={name} onValueChange={setName} />
      <Field label="Description" name="description">
        <TextArea rows={3} value={description} onChange={(event) => setDescription(event.target.value)} />
      </Field>
      <Field label="Tags">
        <MultiCombobox allowCustom aria-label="Tags" placeholder="Add tags" options={[]} values={tags} onChange={setTags} />
      </Field>
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" loading={isSaving}>
          Save
        </Button>
      </DialogActions>
    </Form>
  )
}

interface DashboardsDialogProps {
  teamId: number
  open: boolean
  onClose: () => void
  insight: Insight
  onSave: (changes: InsightChanges) => void
  isSaving: boolean
  error: Error | null
}

export function DashboardsDialog({ open, onClose, ...props }: DashboardsDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} title="On dashboards">
      <DashboardsForm onClose={onClose} {...props} />
    </Dialog>
  )
}

function DashboardsForm({ teamId, onClose, insight, onSave, isSaving, error }: Omit<DashboardsDialogProps, 'open'>) {
  const [ids, setIds] = useState(insight.dashboards.map(String))
  const dashboards = useQuery({
    queryKey: ['dashboards', teamId, 'choices'],
    queryFn: ({ signal }) =>
      request<Page<{ id: number; name: string }>>('GET', projectPath(teamId, 'dashboards/'), { query: { limit: 500 }, signal }),
  })
  if (dashboards.error) return <ErrorState error={dashboards.error} onRetry={() => void dashboards.refetch()} />
  return (
    <Form onSubmit={() => onSave({ dashboards: ids.map(Number) })} error={error}>
      <Field label="Dashboards" name="dashboards">
        <MultiCombobox
          aria-label="Dashboards"
          placeholder="Find a dashboard"
          loading={dashboards.isPending}
          options={(dashboards.data?.results ?? []).map(({ id, name }) => ({ value: String(id), label: name || `Dashboard ${id}` }))}
          values={ids}
          onChange={setIds}
        />
      </Field>
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" loading={isSaving} disabled={dashboards.isPending}>
          Save
        </Button>
      </DialogActions>
    </Form>
  )
}

export function HistoryPanel({ teamId, shortId, open, onClose }: { teamId: number; shortId: string; open: boolean; onClose: () => void }) {
  return (
    <SidePanel open={open} onClose={onClose} title="History">
      {open && <History teamId={teamId} shortId={shortId} />}
    </SidePanel>
  )
}

function History({ teamId, shortId }: { teamId: number; shortId: string }) {
  const { data, error, refetch } = useQuery(historyQuery(teamId, shortId))
  if (error && !data) return <ErrorState error={error} onRetry={() => void refetch()} />
  if (!data) return <LoadingState />
  if (data.results.length === 0) return <EmptyState title="No changes yet" />
  return (
    <ol className="flex flex-col divide-y divide-line">
      {data.results.map(({ id, user, activity, detail, created_at }) => {
        const fields = (detail?.changes ?? []).map(({ field }) => field).filter(Boolean)
        return (
          <li key={id} className="flex flex-col gap-0.5 py-2">
            <span>
              {user ? user.first_name || user.email : 'Someone'} {activity} this
              {fields.length > 0 && `: ${fields.join(', ')}`}
            </span>
            <span className="text-xs text-muted">
              <TimeAgo value={created_at} />
            </span>
          </li>
        )
      })}
    </ol>
  )
}
