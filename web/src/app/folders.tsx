import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ChevronRight, Folder, FolderInput, FolderOpen, FolderPlus, Star } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Input } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { ErrorState, Skeleton } from '@/components/states'
import { toast } from '@/components/toast'
import { cx } from '@/lib/cx'
import { textIn } from '@/lib/forms'

import { addShortcut, createFolder, folderOfQuery, foldersQuery, moveBack, type Moved, moveThings, type Thing } from './api'
import { typeOf } from './kinds'
import { showFolder } from './files-state'
import { useTeamId } from './session'
import { useStars } from './star'

/** The name of the outermost place. Its path is empty. */
export const ROOT = 'Project root'
export const lastOf = (path: string) => path.split('/').pop() || ROOT
export const parentOf = (path: string) => path.split('/').slice(0, -1).join('/')
const depthOf = (path: string) => path.split('/').length

/** "3 items". */
export const count = (number: number, one = 'item') => `${number} ${one}${number === 1 ? '' : 's'}`

export function useMove() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const refresh = () => client.invalidateQueries({ queryKey: ['folders', teamId] })
  const failed = (error: Error) => toast.error('This could not be moved', error.message)
  const undo = (moved: Moved[]) => void moveBack(teamId, moved).then(refresh, failed)
  const move = useMutation({
    mutationFn: ({ items, folder }: { items: Thing[]; folder: string }) => moveThings(teamId, items, folder),
    onSuccess: async ({ moved }, { folder }) => {
      await refresh()
      if (moved.length > 0) toast.undoable(`${count(moved.length)} moved to ${lastOf(folder)}`, () => undo(moved))
    },
    onError: failed,
  })
  const link = useMutation({
    mutationFn: async ({ items, folder }: { items: Thing[]; folder: string }) => {
      for (const item of items) await addShortcut(teamId, item, folder)
    },
    onSuccess: async (_, { items, folder }) => {
      await refresh()
      toast.success(`${count(items.length, 'shortcut')} made in ${lastOf(folder)}`)
    },
    onError: (error) => toast.error('The shortcut could not be made', error.message),
  })
  return { move, link }
}

/** All folders as a tree. One is chosen. */
function FolderPicker({ value, onChange }: { value: string; onChange: (path: string) => void }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const folders = useQuery(foldersQuery(teamId))
  const [search, setSearch] = useState('')
  const [closed, setClosed] = useState<ReadonlySet<string>>(new Set())
  const [naming, setNaming] = useState(false)
  const list = useRef<HTMLDivElement>(null)
  const create = useMutation({
    mutationFn: (path: string) => createFolder(teamId, path),
    onSuccess: async ({ path }) => {
      await client.invalidateQueries({ queryKey: ['folders', teamId] })
      setNaming(false)
      onChange(path)
    },
    onError: (error) => toast.error('The folder could not be made', error.message),
  })

  useEffect(() => {
    list.current?.querySelector('[aria-checked=true]')?.scrollIntoView({ block: 'nearest' })
  }, [folders.data])

  if (folders.error) return <ErrorState error={folders.error} onRetry={() => void folders.refetch()} />
  if (!folders.data) return <Skeleton className="h-60 w-full" />
  const words = search.trim().toLowerCase()
  const isHidden = (path: string) => {
    for (let above = parentOf(path); above !== ''; above = parentOf(above)) if (closed.has(above)) return true
    return false
  }
  const shown = words === '' ? folders.data.filter((path) => !isHidden(path)) : folders.data.filter((path) => path.toLowerCase().includes(words))
  const row = (path: string) => {
    const hasMore = words === '' && folders.data.some((other) => other.startsWith(`${path}/`))
    const isClosed = closed.has(path)
    return (
      <div key={path} className="flex items-center" style={{ paddingLeft: path === '' || words !== '' ? 0 : depthOf(path) * 16 }}>
        <button
          type="button"
          aria-label={`${isClosed ? 'Open' : 'Close'} ${lastOf(path)}`}
          onClick={() => {
            const next = new Set(closed)
            if (!next.delete(path)) next.add(path)
            setClosed(next)
          }}
          className={cx('flex size-6 shrink-0 items-center justify-center rounded-sm text-muted hover:bg-sunken', (!hasMore || path === '') && 'invisible')}
        >
          <ChevronRight size={12} className={isClosed ? undefined : 'rotate-90'} aria-hidden />
        </button>
        <button
          type="button"
          role="radio"
          aria-checked={path === value}
          onClick={() => onChange(path)}
          className="flex h-7 min-w-0 flex-1 items-center gap-2 rounded-md px-2 text-left hover:bg-sunken aria-checked:bg-accent-soft aria-checked:font-medium aria-checked:text-accent pointer-coarse:h-10"
        >
          <Folder size={15} className="shrink-0" aria-hidden />
          <span className="truncate">{words === '' ? lastOf(path) : path || ROOT}</span>
        </button>
      </div>
    )
  }
  return (
    <div className="flex flex-col gap-2">
      <Input aria-label="Search folders" placeholder="Search folders" value={search} onValueChange={setSearch} />
      <div ref={list} role="radiogroup" aria-label="Folder" className="h-[45vh] min-h-48 overflow-y-auto rounded-md border border-line p-1">
        {words === '' && row('')}
        {shown.map(row)}
        {shown.length === 0 && words !== '' && <p className="px-2 py-3 text-muted">No folder has this name.</p>}
      </div>
      {naming ? (
        <form
          className="flex items-center gap-2"
          onSubmit={(event) => {
            event.preventDefault()
            event.stopPropagation()
            const name = textIn(event.currentTarget, 'name')
            if (name !== '') create.mutate(value === '' ? name : `${value}/${name}`)
          }}
        >
          <Input name="name" autoFocus aria-label="Name of the new folder" placeholder={`New folder in ${lastOf(value)}`} maxLength={200} />
          <Button onClick={() => setNaming(false)}>Cancel</Button>
          <Button type="submit" loading={create.isPending}>
            Create
          </Button>
        </form>
      ) : (
        <div>
          <Button size="sm" variant="ghost" icon={<FolderPlus size={14} aria-hidden />} onClick={() => setNaming(true)}>
            New folder in {lastOf(value)}
          </Button>
        </div>
      )}
    </div>
  )
}

interface MoveDialogProps {
  items: Thing[]
  /** The folder that is chosen first. */
  from?: string
  /** Makes shortcuts, and leaves the things where they are. */
  asShortcut?: boolean
  onClose: () => void
  onDone?: () => void
}

/** Chooses a folder for one or several things. Render it only while it is open. */
export function MoveDialog({ items, from = '', asShortcut = false, onClose, onDone }: MoveDialogProps) {
  const [folder, setFolder] = useState(from)
  const { move, link } = useMove()
  const action = asShortcut ? link : move
  const start = () =>
    action.mutate(
      { items, folder },
      {
        onSuccess: () => {
          onDone?.()
          onClose()
        },
      },
    )
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={asShortcut ? 'Select a folder for the shortcut' : 'Select a folder to move to'}
      description={
        asShortcut ? (
          <>The shortcut opens the same thing from {folder || ROOT}.</>
        ) : (
          <>
            You are moving {count(items.length)} to <b>{folder || ROOT}</b>. Everybody in the project sees it there.
          </>
        )
      }
    >
      <FolderPicker value={folder} onChange={setFolder} />
      <div className="mt-3">
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={action.isPending} onClick={start}>
            {asShortcut ? 'Create in' : 'Move to'} {lastOf(folder)}
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

interface MoveToFolderProps extends Thing {
  open: boolean
  onClose: () => void
}

/** "Move to…" for one thing, such as from the menu of its page. */
export function MoveToFolder({ type, ref, open, onClose }: MoveToFolderProps) {
  const teamId = useTeamId()
  const thing = { type: typeOf(type), ref: String(ref) }
  const place = useQuery({ ...folderOfQuery(teamId, thing), enabled: open })
  // Its folder first, so that the dialog opens there.
  if (!open || place.isPending) return null
  return <MoveDialog items={[thing]} from={place.data?.folder ?? ''} onClose={onClose} />
}

/** For the panel of a page: in which folder it is, with a menu to show it there, move it or star it. */
export function FolderOf({ type, ref, name, href }: Thing & { name: string; href: string }) {
  const teamId = useTeamId()
  const thing = { type: typeOf(type), ref: String(ref) }
  const place = useQuery(folderOfQuery(teamId, thing))
  const stars = useStars()
  const [moving, setMoving] = useState(false)
  if (!place.data) return place.error ? null : <Skeleton className="h-8 w-full" />
  const { folder } = place.data
  const isStarred = stars.find({ ...thing, href }) !== undefined
  return (
    <>
      <Menu
        trigger={
          <button
            type="button"
            className="flex h-8 w-full min-w-0 items-center gap-2 rounded-md border border-control bg-surface px-2 text-left hover:bg-sunken pointer-coarse:h-10"
          >
            <FolderOpen size={15} className="shrink-0 text-muted" aria-hidden />
            <span className="sr-only">Folder: </span>
            <span className="truncate" title={folder}>
              {folder || ROOT}
            </span>
          </button>
        }
      >
        <MenuItem icon={<FolderOpen size={14} aria-hidden />} onSelect={() => showFolder(folder)}>
          Open in project tree
        </MenuItem>
        <MenuItem icon={<FolderInput size={14} aria-hidden />} onSelect={() => setMoving(true)}>
          Move to another folder
        </MenuItem>
        <MenuItem icon={<Star size={14} aria-hidden />} onSelect={() => stars.toggle({ ...thing, name, href })}>
          {isStarred ? 'Remove from starred' : 'Add to starred'}
        </MenuItem>
      </Menu>
      {moving && <MoveDialog items={[thing]} from={folder} onClose={() => setMoving(false)} />}
    </>
  )
}
