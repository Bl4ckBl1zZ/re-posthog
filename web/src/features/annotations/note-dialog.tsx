import { useQueryClient } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Popover } from '@/components/popover'
import { Select } from '@/components/select'
import { toast } from '@/components/toast'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import { type Annotation, type AnnotationDraft, annotationsKey, type AnnotationScope, deleteAnnotation, MOST_LETTERS, restoreAnnotation, saveAnnotation } from './api'

/** Where a new note is written. */
export interface NoteStart {
  /** The time on the clock of the project, such as `2026-12-22T14:00` or `2026-12-22`. */
  day?: string | undefined
  insight?: { id: number; name: string } | undefined
  dashboard?: { id: number; name: string } | undefined
}

/** Deletes a note at once, with a way back. */
export function useDeleteNote(onDone?: () => void) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const refresh = () => client.invalidateQueries({ queryKey: annotationsKey(teamId) })
  return useMutation({
    mutationFn: (note: Annotation) => deleteAnnotation(teamId, note.id),
    onSuccess: async (_, note) => {
      onDone?.()
      toast.undo('Annotation deleted', async () => {
        await restoreAnnotation(teamId, note.id)
        await refresh()
      })
      await refresh()
    },
    onError: (error) => toast.error('The annotation could not be deleted', error.message),
  })
}

const EMOJI = ['🚀', '🎉', '🐛', '🔥', '✅', '⚠️', '❌', '📈', '📉', '💡', '💰', '📣', '🎯', '🔧', '🧪', '❄️', '🎄', '📦', '🔒', '👀']

function EmojiPicker({ value, onChange }: { value: string; onChange: (emoji: string) => void }) {
  const [open, setOpen] = useState(false)
  const pick = (emoji: string) => {
    onChange(emoji)
    setOpen(false)
  }
  return (
    <Popover label="Emoji" open={open} onOpenChange={setOpen} trigger={<Button aria-label={value === '' ? 'Choose an emoji' : `Emoji: ${value}`}>{value === '' ? 'Choose…' : value}</Button>}>
      <div className="flex w-64 flex-col gap-2 p-2">
        <div className="grid grid-cols-7 gap-1">
          {EMOJI.map((emoji) => (
            <button key={emoji} type="button" aria-label={emoji} aria-pressed={emoji === value} onClick={() => pick(emoji)} className="flex size-8 items-center justify-center rounded-md text-base hover:bg-sunken aria-pressed:bg-accent-soft">
              {emoji}
            </button>
          ))}
        </div>
        <TextField label="Another one" value={value} maxLength={16} onValueChange={onChange} />
        {value !== '' && (
          <Button size="sm" onClick={() => pick('')}>
            Without an emoji
          </Button>
        )}
      </div>
    </Popover>
  )
}

interface NoteDialogProps {
  /** `null` for a new one. */
  note: Annotation | null
  start?: NoteStart | undefined
  onClose: () => void
}

/** Writes or changes a note, from the list or from a chart. */
export function NoteDialog({ note, start = {}, onClose }: NoteDialogProps) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const { insight, dashboard } = start
  const [emoji, setEmoji] = useState(note?.emoji ?? '')
  const [scope, setScope] = useState<AnnotationScope>(note?.scope ?? 'project')
  const [first] = useState(() => {
    if (!note && start.day) return start.day.length > 10 ? start.day.slice(0, 16).replace(' ', 'T') : `${start.day}T00:00`
    return toLocalInput(note?.date_marker ?? new Date(), team.timezone)
  })
  const form = useRef<HTMLDivElement>(null)
  const save = useMutation({
    mutationFn: (draft: AnnotationDraft) => saveAnnotation(team.id, note?.id ?? null, draft),
    onSuccess: async () => {
      toast.success(note ? 'Annotation saved' : 'Annotation added')
      onClose()
      await client.invalidateQueries({ queryKey: annotationsKey(team.id) })
    },
  })
  const remove = useDeleteNote(onClose)
  // Its own place stays possible, also away from there.
  const item = insight ?? (note?.dashboard_item != null ? { id: note.dashboard_item, name: note.insight_name ?? 'Unnamed insight' } : undefined)
  const board = dashboard ?? (note?.dashboard_id != null ? { id: note.dashboard_id, name: note.dashboard_name ?? 'Unnamed dashboard' } : undefined)
  const scopes: { value: AnnotationScope; label: string }[] = [
    ...(item ? [{ value: 'dashboard_item' as const, label: `Only insight ${item.name}` }] : []),
    ...(board ? [{ value: 'dashboard' as const, label: `Only dashboard ${board.name}` }] : []),
    { value: 'project', label: 'All charts of this project' },
    { value: 'organization', label: 'All charts of all projects' },
  ]
  const placeOf = (): Partial<AnnotationDraft> => {
    if (note && scope === note.scope) return {}
    return {
      scope,
      ...(scope === 'dashboard_item' && item && { dashboard_item: item.id }),
      ...(scope === 'dashboard' && board && { dashboard_id: board.id }),
    }
  }
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={note ? 'Edit annotation' : 'New annotation'} description="Annotations are shown on charts, to say why a line moved.">
      <div
        ref={form}
        onKeyDown={(event) => {
          if (event.key !== 'Enter' || !(event.ctrlKey || event.metaKey)) return
          event.preventDefault()
          form.current?.querySelector('form')?.requestSubmit()
        }}
      >
        <Form<{ date_marker: string; content: string }>
          error={save.error}
          onSubmit={({ date_marker: time, content }) =>
            save.mutate({
              content: content.trim(),
              // Seconds are not in the box, so an unchanged time is sent as it was.
              date_marker: note && time === first ? note.date_marker : fromLocalInput(time, team.timezone).toISOString(),
              ...((note?.emoji ?? '') !== emoji.trim() && { emoji: emoji.trim() === '' ? null : emoji.trim() }),
              ...placeOf(),
            })
          }
        >
          <div className="grid gap-4 sm:grid-cols-2">
            <TextField label={`Date and time (${team.timezone})`} name="date_marker" type="datetime-local" defaultValue={first} required />
            <Field label="Scope">
              <Select options={scopes} value={scope} onChange={setScope} />
            </Field>
          </div>
          <Field label="Content" name="content" hint="Ctrl or Cmd with Enter saves it.">
            <TextArea autoFocus defaultValue={note?.content ?? ''} required maxLength={Math.max(MOST_LETTERS, note?.content.length ?? 0)} rows={3} placeholder="What has happened?" />
          </Field>
          <div className="flex items-center gap-2">
            <span className="font-medium">Emoji</span>
            <EmojiPicker value={emoji} onChange={setEmoji} />
            <span className="text-xs text-muted">Optional</span>
          </div>
          <div className="mt-1 flex flex-wrap justify-end gap-2">
            {note && (
              <span className="mr-auto">
                <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} loading={remove.isPending} onClick={() => remove.mutate(note)}>
                  Delete
                </Button>
              </span>
            )}
            <Button onClick={onClose}>Cancel</Button>
            <Button type="submit" variant="primary" loading={save.isPending}>
              Save
            </Button>
          </div>
        </Form>
      </div>
    </Dialog>
  )
}
