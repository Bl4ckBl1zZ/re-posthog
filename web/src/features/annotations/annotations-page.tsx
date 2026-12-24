import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { MessageSquareText, Pencil, Plus, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Author } from '@/components/author'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { sortedBy } from '@/features/dashboards/sorting'
import { formatDateTime } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type Annotation, annotationQuery, type AnnotationScope, useAnnotations } from './api'
import { SCOPE_NAMES } from './chart-notes'
import { NoteDialog, useDeleteNote } from './note-dialog'
import { COLUMNS } from './routes'

const route = getRouteApi('/signed-in/project/$teamId/annotations')

const SCOPE_FILTERS = [
  { value: 'any', label: 'Any scope' },
  ...(Object.keys(SCOPE_NAMES) as AnnotationScope[]).map((value) => ({ value, label: SCOPE_NAMES[value] })),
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
  return (
    <span className="flex flex-wrap items-center gap-1.5">
      <Badge>{SCOPE_NAMES[note.scope]}</Badge>
      {link && (
        <a href={`/project/${team.id}/${link.path}`} className="text-accent hover:underline">
          {link.name}
        </a>
      )}
    </span>
  )
}

export function AnnotationsPage() {
  const { team } = useCurrentProject()
  const { q: first, scope, note: openId, sort = 'date', ascending = false, new: isNew } = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useState(first ?? '')
  const q = useSettled(text.trim())
  useEffect(() => {
    void navigate({ search: (search) => ({ ...search, q: q || undefined }), replace: true })
  }, [navigate, q])
  const notes = useAnnotations(team.id, q, scope ?? null)
  const known = notes.rows?.find(({ id }) => id === openId)
  // A link can point to one that is not on the first page.
  const single = useQuery({ ...annotationQuery(team.id, openId ?? 0), enabled: openId !== undefined && known === undefined && notes.rows !== undefined })
  const open = known ?? single.data
  const show = (id: number | undefined) => void navigate({ search: (search) => ({ ...search, note: id }) })
  const setNew = (next: boolean) => void navigate({ search: (search) => ({ ...search, new: next || undefined }), replace: true })
  const remove = useDeleteNote()
  const order = { column: sort, descending: !ascending }
  const columns: Column<Annotation>[] = [
    {
      id: 'content',
      header: 'Annotation',
      sortValue: ({ content }) => content,
      cell: ({ id, emoji, content }) => (
        <button type="button" onClick={() => show(id)} className="line-clamp-3 rounded-sm text-left font-semibold wrap-anywhere hover:text-accent hover:underline">
          {emoji && `${emoji} `}
          {content}
        </button>
      ),
    },
    {
      id: 'date',
      header: `Date and time (${team.timezone})`,
      belowOnPhone: true,
      sortValue: ({ date_marker }) => new Date(date_marker).getTime(),
      cell: (note) => <span className="whitespace-nowrap tabular-nums">{formatDateTime(note.date_marker, team.timezone).slice(0, 16)}</span>,
    },
    { id: 'scope', header: 'Scope', belowOnPhone: true, sortValue: ({ scope: of }) => SCOPE_NAMES[of], cell: (note) => <Place note={note} /> },
    {
      id: 'by',
      header: 'Created by',
      belowOnPhone: true,
      sortValue: ({ created_by: by }) => by?.first_name || by?.email,
      cell: ({ created_by }) => <Author of={created_by} />,
    },
    { id: 'created', header: 'Created', belowOnPhone: true, sortValue: ({ created_at }) => created_at, cell: ({ created_at }) => <TimeAgo value={created_at} /> },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      width: '5rem',
      cell: (note) => (
        <span className="inline-flex">
          <IconButton size="sm" label={`Edit ${note.content}`} icon={<Pencil size={14} aria-hidden />} onClick={() => show(note.id)} />
          <IconButton size="sm" label={`Delete ${note.content}`} icon={<Trash2 size={14} aria-hidden />} disabled={remove.isPending} onClick={() => remove.mutate(note)} />
        </span>
      ),
    },
  ]
  return (
    <>
      <SceneHeader
        name="Annotations"
        icon={<MessageSquareText size={18} aria-hidden />}
        canEdit={false}
        description="Notes on your charts, such as a release or a campaign, that say why a line moved."
        actions={
          <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setNew(true)}>
            New annotation
          </Button>
        }
      />
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div className="w-full sm:w-72">
          <Input type="search" aria-label="Search annotations" placeholder="Search annotations" value={text} onValueChange={setText} />
        </div>
        <span className="inline-flex items-center gap-2">
          <span>Scope:</span>
          <Select
            inline
            aria-label="Scope"
            options={SCOPE_FILTERS}
            value={scope ?? 'any'}
            onChange={(next) => void navigate({ search: (search) => ({ ...search, scope: next === 'any' ? undefined : next }) })}
          />
        </span>
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Annotations"
          columns={columns}
          rows={sortedBy(notes.rows, columns, order)}
          rowKey={(note) => note.id}
          error={notes.error}
          onRetry={notes.refetch}
          more={notes.more}
          // Only the rows that are here. The server gives the newest first.
          sort={order}
          onSortChange={({ column, descending }) =>
            void navigate({ search: (search) => ({ ...search, sort: COLUMNS.find((name) => name === column), ascending: descending ? undefined : true }), replace: true })
          }
          empty={
            q || scope ? (
              <EmptyState title="Nothing found" />
            ) : (
              <EmptyState
                icon={<MessageSquareText size={20} aria-hidden />}
                title="No annotations yet"
                action={<Button onClick={() => setNew(true)}>New annotation</Button>}
              >
                Write down what happened and when, and it appears on your charts.
              </EmptyState>
            )
          }
        />
      </div>
      {isNew && <NoteDialog note={null} onClose={() => setNew(false)} />}
      {open && <NoteDialog key={open.id} note={open} onClose={() => show(undefined)} />}
    </>
  )
}
