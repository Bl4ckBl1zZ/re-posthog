import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { MessageSquareText, Pencil, Plus, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { toast } from '@/components/toast'
import { formatDateTime } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import {
  type Annotation,
  type AnnotationDraft,
  annotationsKey,
  type AnnotationScope,
  deleteAnnotation,
  saveAnnotation,
  useAnnotations,
} from './api'

const route = getRouteApi('/signed-in/project/$teamId/annotations')

const SCOPE_LABELS: Record<AnnotationScope, string> = {
  project: 'This project',
  organization: 'All projects',
  dashboard: 'One dashboard',
  dashboard_item: 'One insight',
}
const SCOPE_FILTERS = [
  { value: 'any', label: 'Shown anywhere' },
  ...(Object.keys(SCOPE_LABELS) as AnnotationScope[]).map((value) => ({ value, label: SCOPE_LABELS[value] })),
] as const

/** Where a note is shown, with a link if that is one place. */
function Place({ note }: { note: Annotation }) {
  const { team } = useCurrentProject()
  const link =
    note.scope === 'dashboard_item' && note.insight_short_id !== null
      ? { path: `insights/${note.insight_short_id}`, name: note.insight_name ?? 'Unnamed insight' }
      : note.scope === 'dashboard' && note.dashboard_id !== null
        ? { path: `dashboard/${note.dashboard_id}`, name: note.dashboard_name ?? 'Unnamed dashboard' }
        : null
  if (!link) return SCOPE_LABELS[note.scope]
  return (
    <a href={`/project/${team.id}/${link.path}`} className="text-accent hover:underline">
      {link.name}
    </a>
  )
}

export function AnnotationsPage() {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const { q: first, scope } = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useState(first ?? '')
  const q = useSettled(text.trim())
  /** `null` is a new note. */
  const [editing, setEditing] = useState<Annotation | null | undefined>(undefined)
  const [removing, setRemoving] = useState<Annotation | null>(null)
  useEffect(() => {
    void navigate({ search: (search) => ({ ...search, q: q || undefined }), replace: true })
  }, [navigate, q])
  const notes = useAnnotations(team.id, q, scope ?? null)
  const refresh = () => client.invalidateQueries({ queryKey: annotationsKey(team.id) })
  const remove = useMutation({
    mutationFn: (id: number) => deleteAnnotation(team.id, id),
    onSuccess: async () => {
      setRemoving(null)
      toast.success('Annotation deleted')
      await refresh()
    },
  })
  const columns: Column<Annotation>[] = [
    {
      id: 'content',
      header: 'Annotation',
      cell: ({ emoji, content }) => (
        <span className="line-clamp-3 font-medium wrap-anywhere">
          {emoji && `${emoji} `}
          {content}
        </span>
      ),
    },
    {
      id: 'date',
      header: `Time (${team.timezone})`,
      belowOnPhone: true,
      cell: (note) => <span className="whitespace-nowrap tabular-nums">{formatDateTime(note.date_marker, team.timezone).slice(0, 16)}</span>,
    },
    { id: 'scope', header: 'Shown on', belowOnPhone: true, cell: (note) => <Place note={note} /> },
    {
      id: 'by',
      header: 'By',
      belowOnPhone: true,
      cell: ({ created_by: by }) => (by?.first_name ? by.first_name : by?.email),
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      width: '5rem',
      cell: (note) => (
        <span className="inline-flex">
          <IconButton size="sm" label={`Change ${note.content}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(note)} />
          <IconButton size="sm" label={`Delete ${note.content}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => setRemoving(note)} />
        </span>
      ),
    },
  ]
  return (
    <>
      <PageHeader
        title="Annotations"
        description="Notes on your charts, such as a release or a campaign, that explain why a line moved."
        actions={
          <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setEditing(null)}>
            New annotation
          </Button>
        }
      />
      <div className="mb-3 flex flex-wrap gap-2">
        <div className="w-full sm:w-72">
          <Input type="search" aria-label="Search annotations" placeholder="Search annotations" value={text} onValueChange={setText} />
        </div>
        <Select
          inline
          aria-label="Shown on"
          options={SCOPE_FILTERS}
          value={scope ?? 'any'}
          onChange={(next) =>
            void navigate({ search: (search) => ({ ...search, scope: next === 'any' ? undefined : next }), replace: true })
          }
        />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Annotations"
          columns={columns}
          rows={notes.rows}
          rowKey={(note) => note.id}
          error={notes.error}
          onRetry={notes.refetch}
          more={notes.more}
          empty={
            q || scope ? (
              <EmptyState title="Nothing found" />
            ) : (
              <EmptyState icon={<MessageSquareText size={20} aria-hidden />} title="No annotations yet">Write down what happened and when, and it appears on your charts.</EmptyState>
            )
          }
        />
      </div>
      <Dialog
        open={editing !== undefined}
        onOpenChange={(open) => !open && setEditing(undefined)}
        title={editing === null ? 'New annotation' : 'Change annotation'}
      >
        <NoteForm
          key={editing?.id ?? 'new'}
          note={editing ?? null}
          onDone={async () => {
            setEditing(undefined)
            await refresh()
          }}
          onCancel={() => setEditing(undefined)}
        />
      </Dialog>
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(open) => !open && setRemoving(null)}
        title="Delete this annotation?"
        confirmLabel="Delete annotation"
        onConfirm={() => removing && remove.mutate(removing.id)}
        pending={remove.isPending}
        error={remove.error}
      >
        {removing?.scope === 'organization'
          ? 'It disappears from the charts of all projects in your organization.'
          : 'It disappears from the charts for everyone.'}
      </ConfirmDialog>
    </>
  )
}

interface NoteFormProps {
  note: Annotation | null
  onDone: () => Promise<void>
  onCancel: () => void
}

function NoteForm({ note, onDone, onCancel }: NoteFormProps) {
  const { team } = useCurrentProject()
  const [content, setContent] = useState(note?.content ?? '')
  const [scope, setScope] = useState<'project' | 'organization'>(note?.scope === 'organization' ? 'organization' : 'project')
  const [start] = useState(() => toLocalInput(note?.date_marker ?? new Date(), team.timezone))
  const isOnOnePlace = note?.scope === 'dashboard' || note?.scope === 'dashboard_item'
  const save = useMutation({
    mutationFn: (draft: AnnotationDraft) => saveAnnotation(team.id, note?.id ?? null, draft),
    onSuccess: async () => {
      toast.success('Saved')
      await onDone()
    },
  })
  return (
    <Form<{ date_marker: string }>
      error={save.error}
      onSubmit={({ date_marker: time }) =>
        save.mutate({
          content: content.trim(),
          // Seconds are not in the box, so an unchanged time is sent as it was.
          date_marker:
            note && time === start ? note.date_marker : fromLocalInput(time, team.timezone).toISOString(),
          ...(!isOnOnePlace && { scope }),
        })
      }
    >
      <Field label="Text" name="content">
        <TextArea value={content} onChange={(event) => setContent(event.target.value)} required maxLength={8192} rows={3} />
      </Field>
      <TextField label={`Time (${team.timezone})`} name="date_marker" type="datetime-local" defaultValue={start} required />
      {!isOnOnePlace && (
        <Field label="Shown on">
          <Select
            options={[
              { value: 'project', label: 'All charts of this project' },
              { value: 'organization', label: 'All charts of all projects' },
            ]}
            value={scope}
            onChange={setScope}
          />
        </Field>
      )}
      <DialogActions>
        <Button onClick={onCancel}>Cancel</Button>
        <Button type="submit" variant="primary" loading={save.isPending}>
          Save
        </Button>
      </DialogActions>
    </Form>
  )
}
