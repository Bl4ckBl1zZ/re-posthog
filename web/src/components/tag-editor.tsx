import { type QueryClient, useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { projectPath, request } from '@/api/request'
import { useTeamId } from '@/app/session'

import { Badge } from './badge'
import { MultiCombobox } from './combobox'
import { toast } from './toast'

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null

/** Tags of everything that the app has loaded so far. For a server that cannot list them. */
function loadedTags(client: QueryClient): string[] {
  const found = new Set<string>()
  const look = (value: unknown, depth: number) => {
    if (Array.isArray(value)) for (const item of value.slice(0, 200)) look(item, depth)
    else if (isObject(value)) {
      if (Array.isArray(value.tags)) for (const tag of value.tags) if (typeof tag === 'string') found.add(tag)
      if (depth > 0) for (const key of ['results', 'pages']) if (key in value) look(value[key], depth - 1)
    }
  }
  for (const query of client.getQueryCache().getAll()) look(query.state.data, 2)
  return [...found]
}

/** Every tag of the project, by name. */
export function useProjectTags(teamId: number, enabled = true) {
  const client = useQueryClient()
  return useQuery({
    queryKey: ['tags', teamId],
    queryFn: ({ signal }) => request<string[]>('GET', projectPath(teamId, 'tags/'), { signal }).catch(() => loadedTags(client)),
    select: (tags) => tags.toSorted((a, b) => a.localeCompare(b)),
    staleTime: 60_000,
    enabled,
  })
}

/** `growth` is `Growth`, if that is there already. */
export function toKnownTag(typed: string, known: readonly string[]): string {
  const text = typed.trim()
  return known.includes(text) ? text : (known.find((tag) => tag.toLowerCase() === text.toLowerCase()) ?? text)
}

interface TagEditorProps {
  tags: string[]
  /** Saves at once, with every tag that is added or removed. */
  onChange: (tags: string[]) => Promise<unknown>
  canEdit?: boolean
}

/** The tags of a thing. A click edits them in place, with those of the project to choose from. */
export function TagEditor({ tags, onChange, canEdit = true }: TagEditorProps) {
  const teamId = useTeamId()
  const [isEditing, setEditing] = useState(false)
  // What was chosen, until the server has it. Two quick changes must not undo each other.
  const [chosen, setChosen] = useState<string[] | null>(null)
  const waiting = useRef(0)
  const box = useRef<HTMLDivElement>(null)
  const known = useProjectTags(teamId, isEditing)
  const shown = chosen ?? tags

  useEffect(() => {
    if (!isEditing) return
    box.current?.querySelector('input')?.focus()
    const onPointerDown = ({ target }: PointerEvent) => {
      // The list of tags is not inside of this box.
      if (target instanceof Element && !box.current?.contains(target) && !target.closest('[role=listbox], [role=dialog]')) setEditing(false)
    }
    document.addEventListener('pointerdown', onPointerDown)
    return () => document.removeEventListener('pointerdown', onPointerDown)
  }, [isEditing])

  const change = (next: string[]) => {
    const clean = [...new Set(next.map((tag) => toKnownTag(tag, [...shown, ...(known.data ?? [])])).filter((tag) => tag !== ''))]
    setChosen(clean)
    waiting.current += 1
    const isLast = () => (waiting.current -= 1) === 0
    onChange(clean).then(
      () => {
        if (isLast()) setChosen(null)
      },
      (error: unknown) => {
        isLast()
        setChosen(null)
        toast.error('The tags were not saved', error instanceof Error ? error.message : undefined)
      },
    )
  }

  const chips = shown.map((tag) => <Badge key={tag}>{tag}</Badge>)
  if (!canEdit) {
    return <div className="flex min-h-7 flex-wrap items-center gap-1">{chips.length > 0 ? chips : <span className="text-muted">No tags</span>}</div>
  }
  if (!isEditing) {
    return (
      <button
        type="button"
        aria-label={shown.length === 0 ? 'Add tags' : `Edit tags: ${shown.join(', ')}`}
        onClick={() => setEditing(true)}
        className="group flex min-h-7 w-full flex-wrap items-center gap-1 rounded-md px-1.5 py-1 text-left hover:bg-sunken"
      >
        {chips.length > 0 ? chips : <span className="text-muted">Click to add tags</span>}
        <Pencil size={12} className="ml-auto text-muted opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100" aria-hidden />
      </button>
    )
  }
  return (
    <div
      ref={box}
      onBlur={({ relatedTarget: next }) => {
        if (next instanceof Element && !box.current?.contains(next) && !next.closest('[role=listbox], [role=dialog]')) setEditing(false)
      }}
      onKeyDown={(event) => {
        if (event.key === 'Escape' && !event.defaultPrevented) setEditing(false)
      }}
    >
      <MultiCombobox
        aria-label="Tags"
        placeholder="Add a tag"
        allowCustom
        options={(known.data ?? []).map((tag) => ({ value: tag, label: tag }))}
        values={shown}
        onChange={change}
        loading={known.isPending}
      />
    </div>
  )
}
