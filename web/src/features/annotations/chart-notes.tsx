import { useQuery } from '@tanstack/react-query'
import { MessageSquarePlus, Pencil, Plus } from 'lucide-react'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Popover } from '@/components/popover'
import { TimeAgo } from '@/components/time'
import { formatDateTime, plural } from '@/lib/format'

import type { Annotation, AnnotationScope } from './api'
import { notesQuery } from './on-charts'

export const SCOPE_NAMES: Record<AnnotationScope, string> = {
  dashboard_item: 'Insight',
  dashboard: 'Dashboard',
  project: 'Project',
  organization: 'Organisation',
}

/** One period below a chart, as `annotationSlot` of the charts gives it. */
export interface NotePlace {
  /** The start of the period. */
  day: string
  title: string
  notes: readonly { id: number | string }[]
}

interface NotesMarkProps {
  place: NotePlace
  onNew: (day: string) => void
  onEdit: (note: Annotation) => void
}

/** The mark of a period: how many notes it has, all of them after a click, and the way to a new one. */
export function NotesMark({ place: { day, title, notes }, onNew, onEdit }: NotesMarkProps) {
  const { team } = useCurrentProject()
  const [open, setOpen] = useState(false)
  const { data } = useQuery({ ...notesQuery(team.id), enabled: notes.length > 0 })
  if (notes.length === 0) {
    return (
      <button type="button" aria-label={`Add annotation on ${title}`} title="Add annotation" onClick={() => onNew(day)} className="flex size-5 items-center justify-center rounded-full bg-sunken text-muted hover:text-text">
        <Plus size={12} aria-hidden />
      </button>
    )
  }
  const ids = new Set(notes.map(({ id }) => String(id)))
  const found = (data ?? []).filter(({ id }) => ids.has(String(id)))
  const [first] = found
  const go = (action: () => void) => () => {
    setOpen(false)
    action()
  }
  return (
    <Popover
      label={`Annotations of ${title}`}
      align="center"
      open={open}
      onOpenChange={setOpen}
      trigger={
        <button
          type="button"
          aria-label={`${plural(notes.length, 'annotation')} on ${title}`}
          className="flex h-5 min-w-5 items-center justify-center rounded-full bg-solid px-1 text-xs font-medium text-on-solid hover:bg-solid-hover"
        >
          {notes.length === 1 && first?.emoji ? first.emoji : notes.length}
        </button>
      }
    >
      {/* The chart below must not take this for a mouse on another period. */}
      <div className="flex w-[min(22rem,calc(100vw-2rem))] flex-col gap-2 p-3" onPointerMove={(event) => event.stopPropagation()} onPointerDown={(event) => event.stopPropagation()}>
        <p className="font-medium">
          {plural(notes.length, 'annotation')} • {title}
        </p>
        <ul className="flex max-h-72 flex-col divide-y divide-line overflow-y-auto">
          {found.map((note) => (
            <li key={note.id} className="flex items-start gap-2 py-2">
              <div className="min-w-0 flex-1">
                <p className="wrap-anywhere whitespace-pre-line">
                  {note.emoji && `${note.emoji} `}
                  {note.content}
                </p>
                <p className="mt-0.5 text-xs text-muted">
                  {SCOPE_NAMES[note.scope]} · {formatDateTime(note.date_marker, team.timezone).slice(0, 16)}
                </p>
                <p className="text-xs text-muted">
                  {note.created_by?.first_name || note.created_by?.email || 'Somebody'} · <TimeAgo value={note.created_at} />
                </p>
              </div>
              <IconButton size="sm" label={`Edit ${note.content}`} icon={<Pencil size={14} aria-hidden />} onClick={go(() => onEdit(note))} />
            </li>
          ))}
        </ul>
        <div>
          <Button size="sm" icon={<MessageSquarePlus size={14} aria-hidden />} onClick={go(() => onNew(day))}>
            Add annotation
          </Button>
        </div>
      </div>
    </Popover>
  )
}
