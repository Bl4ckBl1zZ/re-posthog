import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useRouter, useRouterState } from '@tanstack/react-router'
import {
  ChevronRight,
  Ellipsis,
  Folder,
  FolderInput,
  FolderOpen,
  FolderPlus,
  Link2,
  ListFilter,
  Pencil,
  Plus,
  Star,
  StarOff,
  Trash2,
  X,
} from 'lucide-react'
import { createContext, type DragEvent, type ReactNode, useContext, useEffect, useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Input } from '@/components/field'
import { Menu, MenuChoice, type MenuEntry, MenuItems } from '@/components/menu'
import { Skeleton } from '@/components/states'
import { PickBox } from '@/components/switch'
import { toast } from '@/components/toast'
import { cx } from '@/lib/cx'
import { textIn } from '@/lib/forms'
import { useSettled } from '@/lib/use-settled'

import {
  addShortcut,
  bringBack,
  createFolder,
  deleteFolder,
  deleteShortcut,
  entriesQuery,
  type FolderEntry,
  type FolderFilter,
  folderOfQuery,
  foldersQuery,
  recentQuery,
  renameFolder,
  type Thing,
} from './api'
import { CREATABLE, createIn } from './create-in'
import { isRecentOpen, openFolders, showFolder } from './files-state'
import { count, lastOf, MoveDialog, parentOf, ROOT, useMove } from './folders'
import { FOLDER_KINDS, iconOf, kindOf } from './kinds'
import { local } from './local'
import { belowProject, inProject } from './place'
import { Section } from './section'
import { useTeamId } from './session'
import { linkEntries, SideRow } from './side-row'
import { useStars } from './star'
import { StarredList } from './starred-list'

const sortBy = local<string>('files.sort', 'name')
const ofKind = local<string>('files.kind', '')
const isMine = local<boolean>('files.mine', false)

/** Always there, so they can be neither renamed nor deleted. */
const FIXED = new Set(['Unfiled', ...FOLDER_KINDS.map(({ many }) => `Unfiled/${many}`)])
export const isFixed = (path: string) => FIXED.has(path)

/** The folders directly in this one. */
export const childrenOf = (paths: readonly string[], folder: string) => paths.filter((path) => parentOf(path) === folder)

const keyOf = ({ type, ref, shortcut }: Pick<FolderEntry, 'type' | 'ref' | 'shortcut'>) => `${type} ${ref} ${shortcut ?? ''}`
const hrefOf = ({ type, ref, name }: Thing & { name: string }) => kindOf(type)?.path(encodeURIComponent(ref), encodeURIComponent(name)) ?? ''

/** What is dragged now. The browser tells its content only at the end. */
let dragged: { items: Thing[] } | { folder: string } | null = null

interface Tree {
  paths: readonly string[]
  filter: Pick<FolderFilter, 'sort'>
  /** Null as long as nothing is being chosen. */
  picked: ReadonlyMap<string, FolderEntry> | null
  pick: (entry: FolderEntry) => void
  startPicking: (entry: FolderEntry) => void
  drop: (folder: string) => void
  rename: (path: string, to: string) => void
  setAction: (action: Action | null) => void
}
type Action = { kind: 'move'; items: Thing[]; from: string } | { kind: 'link'; items: Thing[]; from: string } | { kind: 'delete'; folder: string }

const TreeContext = createContext<Tree | null>(null)
function useTree(): Tree {
  const tree = useContext(TreeContext)
  if (!tree) throw new Error('A row of the tree stands outside of it.')
  return tree
}

/** Everything that people have made in the project, in folders that all of them share. */
export function FilesTab() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [search, setSearch] = useState('')
  const words = useSettled(search.trim())
  const kind = ofKind.use()
  const mine = isMine.use()
  const sort = sortBy.use() === 'newest' ? 'newest' : 'name'
  const [picked, setPicked] = useState<ReadonlyMap<string, FolderEntry> | null>(null)
  const [naming, setNaming] = useState(false)
  const [action, setAction] = useState<Action | null>(null)
  const folders = useQuery(foldersQuery(teamId))
  const { move } = useMove()

  const refresh = () => client.invalidateQueries({ queryKey: ['folders', teamId] })
  const create = useMutation({
    mutationFn: (path: string) => createFolder(teamId, path),
    onSuccess: async ({ path }) => {
      await refresh()
      setNaming(false)
      showFolder(parentOf(path))
    },
    onError: (error) => toast.error('The folder could not be made', error.message),
  })
  const rename = useMutation({
    mutationFn: ({ path, to }: { path: string; to: string }) => renameFolder(teamId, path, to),
    onSuccess: async (_, { path, to }) => {
      // Open ones stay open under their new name.
      openFolders.set(openFolders.get().map((open) => (open === path || open.startsWith(`${path}/`) ? to + open.slice(path.length) : open)))
      await Promise.all([refresh(), client.invalidateQueries({ queryKey: ['starred', teamId] })])
      if (parentOf(path) !== parentOf(to)) {
        toast.undo(`${lastOf(path)} moved to ${lastOf(parentOf(to))}`, () => renameFolder(teamId, to, path).finally(refresh))
      }
    },
    onError: (error) => toast.error('The folder could not be changed', error.message),
  })
  const remove = useMutation({
    mutationFn: (path: string) => deleteFolder(teamId, path),
    onSuccess: async (deleted, path) => {
      setAction(null)
      await Promise.all([refresh(), client.invalidateQueries({ queryKey: ['starred', teamId] })])
      toast.undo(`${lastOf(path)} deleted`, () => bringBack(teamId, deleted).finally(refresh))
    },
    onError: (error) => toast.error('The folder could not be deleted', error.message),
  })

  const pick = (entry: FolderEntry) =>
    setPicked((before) => {
      const next = new Map(before)
      if (!next.delete(keyOf(entry))) next.set(keyOf(entry), entry)
      return next
    })
  const tree: Tree = {
    paths: folders.data ?? [],
    filter: { sort },
    picked,
    pick,
    startPicking: (entry) => setPicked(new Map([[keyOf(entry), entry]])),
    drop: (folder) => {
      const what = dragged
      dragged = null
      if (!what) return
      if ('items' in what) move.mutate({ items: what.items, folder }, { onSuccess: () => setPicked((before) => before && new Map()) })
      else if (parentOf(what.folder) !== folder) {
        rename.mutate({ path: what.folder, to: folder === '' ? lastOf(what.folder) : `${folder}/${lastOf(what.folder)}` })
      }
    },
    rename: (path, to) => rename.mutate({ path, to: parentOf(path) === '' ? to : `${parentOf(path)}/${to}` }),
    setAction,
  }
  const isFlat = words !== '' || kind !== '' || mine
  const chosen = [...(picked?.values() ?? [])]

  return (
    <TreeContext value={tree}>
      <div className="flex min-h-0 flex-1 flex-col">
        <div className="flex items-center gap-1 pb-2">
          <Input aria-label="Search files" placeholder="Search files" type="search" value={search} onValueChange={setSearch} />
          <Menu
            align="end"
            trigger={<IconButton label="Options for files" icon={isFlat && words === '' ? <ListFilter size={16} className="text-accent" aria-hidden /> : <Ellipsis size={16} aria-hidden />} />}
          >
            <MenuItems
              items={[
                { label: 'New folder', icon: <FolderPlus size={14} aria-hidden />, onSelect: () => setNaming(true) },
                { label: picked ? 'Stop choosing several' : 'Choose several', onSelect: () => setPicked(picked ? null : new Map()) },
                { label: mine ? 'Show what everybody has made' : 'Show only what I have made', separator: true, onSelect: () => isMine.set(!mine) },
                isFlat && {
                  label: 'Clear all filters',
                  icon: <X size={14} aria-hidden />,
                  onSelect: () => {
                    setSearch('')
                    ofKind.set('')
                    isMine.set(false)
                  },
                },
              ]}
            />
            <MenuChoice
              label="Order"
              value={sort}
              options={[
                { value: 'name', label: 'By name' },
                { value: 'newest', label: 'Newest first' },
              ]}
              onChange={sortBy.set}
            />
            <MenuChoice
              label="Show"
              value={kind}
              options={[{ value: '', label: 'Everything' }, ...FOLDER_KINDS.map(({ type, many }) => ({ value: type, label: many }))]}
              onChange={ofKind.set}
            />
          </Menu>
        </div>

        <div className="-mx-2 flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-2 pb-6">
          {isFlat ? (
            <Hits filter={{ search: words || undefined, type: kind || undefined, mine: mine || undefined, sort }} folders={words === '' ? [] : tree.paths} words={words} />
          ) : (
            <>
              <Section title="Starred" name="files.starred">
                <StarredList onlyFolders />
              </Section>
              <Recents />
              <Section title="Files" name="files.tree">
                {folders.error ? (
                  <p className="px-2 py-1 text-xs text-muted">
                    The folders could not be loaded.{' '}
                    <button type="button" className="font-medium text-accent" onClick={() => void folders.refetch()}>
                      Try again
                    </button>
                  </p>
                ) : folders.isPending ? (
                  <Skeleton className="h-24 w-full" />
                ) : (
                  <ul aria-label="Files" className="flex flex-col gap-px">
                    {naming && (
                      <NameBox label="Name of the new folder" value="" depth={0} onCancel={() => setNaming(false)} onSave={(name) => create.mutate(name)} />
                    )}
                    <Inside folder="" depth={0} />
                    <DropRoot />
                  </ul>
                )}
              </Section>
            </>
          )}
        </div>

        {picked && (
          <div role="group" aria-label="Chosen files" className="flex items-center gap-1 border-t border-line py-2">
            <span className="flex-1 text-xs text-muted">{count(chosen.length)}</span>
            <Button size="sm" disabled={chosen.length === 0} onClick={() => setAction({ kind: 'move', items: chosen, from: chosen[0]?.folder ?? '' })}>
              Move to…
            </Button>
            <IconButton size="sm" label="Stop choosing" icon={<X size={14} aria-hidden />} onClick={() => setPicked(null)} />
          </div>
        )}
      </div>
      {(action?.kind === 'move' || action?.kind === 'link') && (
        <MoveDialog
          items={action.items}
          from={action.from}
          asShortcut={action.kind === 'link'}
          onClose={() => setAction(null)}
          onDone={() => setPicked((before) => before && new Map())}
        />
      )}
      {action?.kind === 'delete' && (
        <ConfirmDialog
          open
          onOpenChange={(open) => !open && setAction(null)}
          title={`Delete the folder ${lastOf(action.folder)}?`}
          confirmLabel="Delete folder"
          pending={remove.isPending}
          onConfirm={() => remove.mutate(action.folder)}
        >
          Nothing in it is lost: it moves to {lastOf(parentOf(action.folder))}. Everybody in the project sees the change.
        </ConfirmDialog>
      )}
    </TreeContext>
  )
}

/** The last things this person has opened, of any kind. Closed at first. */
function Recents() {
  const teamId = useTeamId()
  const open = isRecentOpen.use()
  const recent = useQuery({ ...recentQuery(teamId), enabled: open })
  const path = useRouterState({ select: (state) => belowProject(state.location.pathname) })
  return (
    <Section title="Recents" state={isRecentOpen}>
      {recent.isPending && open && <Skeleton className="h-16 w-full" />}
      {(recent.data?.length === 0 || recent.error) && (
        <p className="px-2 py-1 text-xs text-muted">{recent.error ? 'They could not be loaded.' : 'What you open appears here.'}</p>
      )}
      <ul aria-label="Recents" className="flex flex-col gap-px">
        {(recent.data ?? []).slice(0, 15).map(({ type, ref, name, href }) => (
          <SideRow
            key={`${type} ${ref}`}
            icon={iconOf(type)}
            label={name || 'Untitled'}
            href={inProject(teamId, href)}
            isCurrent={href === path}
            menu={linkEntries(inProject(teamId, href))}
          />
        ))}
      </ul>
    </Section>
  )
}

/** All files that fit a search or filter, without the folders around them. */
function Hits({ filter, folders, words }: { filter: FolderFilter; folders: readonly string[]; words: string }) {
  const teamId = useTeamId()
  const entries = useQuery(entriesQuery(teamId, filter))
  const parts = words.toLowerCase().split(/\s+/)
  const inName = words === '' ? [] : folders.filter((path) => parts.every((word) => lastOf(path).toLowerCase().includes(word))).slice(0, 20)
  if (entries.error) return <p className="px-2 py-1 text-xs text-muted">The files could not be loaded. {entries.error.message}</p>
  if (!entries.data) return <Skeleton className="h-24 w-full" />
  const { results, more } = entries.data
  if (results.length === 0 && inName.length === 0) return <p className="px-2 py-3 text-muted">No file fits.</p>
  return (
    <ul aria-label="Files that fit" className="flex flex-col gap-px">
      {inName.map((path) => (
        <SideRow key={path} icon={Folder} label={lastOf(path)} hint={parentOf(path) || ROOT} onPress={() => showFolder(path)} />
      ))}
      {results.map((entry) => (
        <Entry key={keyOf(entry)} entry={entry} depth={0} withFolder />
      ))}
      {more && <li className="px-2 py-1 text-xs text-muted">There are more. Search for a part of the name.</li>}
    </ul>
  )
}

const indent = (depth: number): ReactNode => depth > 0 && <span aria-hidden className="shrink-0" style={{ width: depth * 12 }} />

/** The folders in this one, then its files. */
function Inside({ folder, depth }: { folder: string; depth: number }) {
  const teamId = useTeamId()
  const { paths, filter } = useTree()
  const entries = useQuery(entriesQuery(teamId, { folder, ...filter }))
  const folders = childrenOf(paths, folder)
  return (
    <>
      {folders.map((path) => (
        <FolderRow key={path} path={path} depth={depth} />
      ))}
      {entries.data?.results.map((entry) => <Entry key={keyOf(entry)} entry={entry} depth={depth} />)}
      {entries.isPending && (
        <li className="py-1" style={{ paddingLeft: depth * 12 + 24 }}>
          <Skeleton className="h-4 w-2/3" />
        </li>
      )}
      {entries.error && <Note depth={depth}>Its files could not be loaded.</Note>}
      {entries.data?.more && <Note depth={depth}>There are more. Use the search above.</Note>}
      {entries.data?.results.length === 0 && folders.length === 0 && folder !== '' && <Note depth={depth}>Empty</Note>}
    </>
  )
}

function Note({ depth, children }: { depth: number; children: ReactNode }) {
  return (
    <li className="py-1 text-xs text-muted" style={{ paddingLeft: depth * 12 + 28 }}>
      {children}
    </li>
  )
}

/** A row that takes files and folders. Stays marked while they are over it, and opens after a moment. */
function useDrop(folder: string, open?: () => void) {
  const { drop } = useTree()
  const [isOver, setOver] = useState(false)
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])
  const fitsIn = () => {
    if (!dragged) return false
    // Not into itself, nor into what is inside of it.
    return 'items' in dragged || (folder !== dragged.folder && !folder.startsWith(`${dragged.folder}/`))
  }
  const leave = () => {
    clearTimeout(timer.current)
    setOver(false)
  }
  return {
    isOver,
    events: {
      onDragEnter: () => {
        if (!fitsIn()) return
        setOver(true)
        clearTimeout(timer.current)
        if (open) timer.current = setTimeout(open, 700)
      },
      onDragOver: (event: DragEvent) => {
        if (!fitsIn()) return
        event.preventDefault()
        event.dataTransfer.dropEffect = 'move'
        if (!isOver) setOver(true)
      },
      onDragLeave: (event: DragEvent) => {
        // Going over its icon is no leaving.
        if (event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget)) return
        leave()
      },
      onDrop: (event: DragEvent) => {
        event.preventDefault()
        leave()
        if (fitsIn()) drop(folder)
      },
    },
  }
}

/** The room below the tree, for what should lie in no folder. */
function DropRoot() {
  const { isOver, events } = useDrop('')
  return <li {...events} className={cx('mt-1 h-8 rounded-md', isOver && 'bg-accent-soft outline-1 outline-accent')} />
}

function FolderRow({ path, depth }: { path: string; depth: number }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const router = useRouter()
  const { rename, setAction } = useTree()
  const open = openFolders.use().includes(path)
  const [editing, setEditing] = useState<'name' | 'new' | null>(null)
  const stars = useStars()
  const name = lastOf(path)
  const star = { type: 'folder', ref: path, name, href: '' }
  const isStarred = stars.find(star) !== undefined
  const setOpen = (next: boolean) => {
    const others = openFolders.get().filter((other) => other !== path)
    openFolders.set(next ? [...others, path] : others)
  }
  const { isOver, events } = useDrop(path, () => setOpen(true))
  const create = useMutation({
    mutationFn: (part: string) => createFolder(teamId, `${path}/${part}`),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['folders', teamId] })
      setEditing(null)
    },
    onError: (error) => toast.error('The folder could not be made', error.message),
  })

  const menu: MenuEntry[] = [
    {
      label: 'New…',
      icon: <Plus size={14} aria-hidden />,
      items: [
        {
          label: 'Folder',
          icon: <FolderPlus size={14} aria-hidden />,
          onSelect: () => {
            setOpen(true)
            setEditing('new')
          },
        },
        ...CREATABLE.map(({ type, one, icon: Icon, create: page = '' }, index): MenuEntry => ({
          label: one,
          icon: <Icon size={14} aria-hidden />,
          separator: index === 0,
          onSelect: () => {
            createIn(type, path)
            router.history.push(inProject(teamId, page))
          },
        })),
      ],
    },
    {
      label: isStarred ? 'Remove from starred' : 'Add to starred',
      icon: isStarred ? <StarOff size={14} aria-hidden /> : <Star size={14} aria-hidden />,
      onSelect: () => stars.toggle(star),
    },
    !isFixed(path) && { label: 'Rename', icon: <Pencil size={14} aria-hidden />, separator: true, onSelect: () => setEditing('name') },
    !isFixed(path) && { label: 'Delete folder', icon: <Trash2 size={14} aria-hidden />, danger: true, onSelect: () => setAction({ kind: 'delete', folder: path }) },
  ]
  if (editing === 'name') {
    return (
      <NameBox
        label={`New name of ${name}`}
        value={name}
        depth={depth}
        onCancel={() => setEditing(null)}
        onSave={(next) => {
          setEditing(null)
          if (next !== name) rename(path, next)
        }}
      />
    )
  }
  return (
    <>
      <SideRow
        icon={open ? FolderOpen : Folder}
        label={name}
        onPress={() => setOpen(!open)}
        isExpanded={open}
        isTarget={isOver}
        before={
          <>
            {indent(depth)}
            <ChevronRight size={12} aria-hidden className={cx('-mr-1 ml-1 shrink-0 text-muted transition-transform', open && 'rotate-90')} />
          </>
        }
        menu={menu}
        draggable={!isFixed(path)}
        onDragStart={(event) => {
          event.dataTransfer.effectAllowed = 'move'
          event.dataTransfer.setData('text/plain', path)
          dragged = { folder: path }
        }}
        onDragEnd={() => (dragged = null)}
        onKeyDown={(event) => {
          if (event.key === 'F2' && !isFixed(path)) setEditing('name')
          else if (event.key === 'ArrowRight' && !open) setOpen(true)
          else if (event.key === 'ArrowLeft' && open) setOpen(false)
        }}
        {...events}
      />
      {open && (
        <>
          {editing === 'new' && (
            <NameBox label="Name of the new folder" value="" depth={depth + 1} onCancel={() => setEditing(null)} onSave={(part) => create.mutate(part)} />
          )}
          <Inside folder={path} depth={depth + 1} />
        </>
      )}
    </>
  )
}

function Entry({ entry, depth, withFolder = false }: { entry: FolderEntry; depth: number; withFolder?: boolean }) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const { picked, pick, startPicking, setAction } = useTree()
  const path = useRouterState({ select: (state) => belowProject(state.location.pathname) })
  const stars = useStars()
  const { type, ref, folder, shortcut } = entry
  const name = entry.name || 'Untitled'
  const below = hrefOf(entry)
  const href = inProject(teamId, below)
  const star = { type, ref, name, href: below }
  const isStarred = stars.find(star) !== undefined
  const isPicked = picked?.has(keyOf(entry)) ?? false
  const unlink = useMutation({
    mutationFn: (id: number) => deleteShortcut(teamId, id),
    onSuccess: async () => {
      const refresh = () => client.invalidateQueries({ queryKey: ['folders', teamId] })
      await refresh()
      toast.undo('Shortcut deleted', () => addShortcut(teamId, { type, ref }, folder).finally(refresh))
    },
    onError: (error) => toast.error('The shortcut could not be deleted', error.message),
  })
  const items = isPicked && picked ? [...picked.values()] : [entry]
  const menu: MenuEntry[] = [
    ...linkEntries(href),
    {
      label: isStarred ? 'Remove from starred' : 'Add to starred',
      icon: isStarred ? <StarOff size={14} aria-hidden /> : <Star size={14} aria-hidden />,
      separator: true,
      onSelect: () => stars.toggle(star),
    },
    shortcut === null
      ? { label: 'Move to…', icon: <FolderInput size={14} aria-hidden />, onSelect: () => setAction({ kind: 'move', items, from: folder }) }
      : { label: 'Show original', icon: <FolderOpen size={14} aria-hidden />, onSelect: () => void showOriginal() },
    { label: 'Create shortcut in…', icon: <Link2 size={14} aria-hidden />, onSelect: () => setAction({ kind: 'link', items, from: folder }) },
    withFolder && { label: 'Show in its folder', icon: <FolderOpen size={14} aria-hidden />, onSelect: () => reveal(folder) },
    !picked && shortcut === null && { label: 'Choose several', onSelect: () => startPicking(entry) },
    shortcut !== null && { label: 'Delete shortcut', icon: <Trash2 size={14} aria-hidden />, danger: true, separator: true, onSelect: () => unlink.mutate(shortcut) },
  ]
  /** Out of the search, too. */
  const reveal = (place: string) => {
    ofKind.set('')
    isMine.set(false)
    showFolder(place)
  }
  const showOriginal = async () => {
    const found = await client.fetchQuery(folderOfQuery(teamId, entry)).catch(() => undefined)
    if (found) reveal(found.folder)
    else toast.error('The original could not be found')
  }
  return (
    <SideRow
      icon={iconOf(type)}
      label={name}
      href={href}
      isCurrent={path === below}
      hint={withFolder ? lastOf(folder) : shortcut !== null ? 'Shortcut' : undefined}
      before={
        <>
          {indent(depth)}
          {depth > 0 && <span aria-hidden className="w-3 shrink-0" />}
          {picked && shortcut === null && (
            <span className="ml-1 flex">
              <PickBox label={`Choose ${name}`} checked={isPicked} onChange={() => pick(entry)} />
            </span>
          )}
        </>
      }
      menu={menu}
      // A shortcut stays where it is: only the thing itself has one place.
      draggable={shortcut === null}
      onDragStart={(event) => {
        event.dataTransfer.effectAllowed = 'move'
        event.dataTransfer.setData('text/plain', name)
        dragged = { items: items.filter((item) => item.shortcut === null) }
      }}
      onDragEnd={() => (dragged = null)}
    />
  )
}

/** A name that is typed right in the tree. Enter saves, Escape and leaving it give up. */
function NameBox({ label, value, depth, onSave, onCancel }: { label: string; value: string; depth: number; onSave: (name: string) => void; onCancel: () => void }) {
  const opened = useRef(0)
  useEffect(() => {
    opened.current = performance.now()
  }, [])
  return (
    <li className="flex items-center gap-2 py-px pr-1" style={{ paddingLeft: depth * 12 + 8 }}>
      <Folder size={15} className="shrink-0 text-muted" aria-hidden />
      <form
        className="min-w-0 flex-1"
        onSubmit={(event) => {
          event.preventDefault()
          const name = textIn(event.currentTarget, 'name')
          if (name === '') onCancel()
          else onSave(name)
        }}
      >
        <Input
          name="name"
          aria-label={label}
          defaultValue={value}
          autoFocus
          maxLength={200}
          autoComplete="off"
          onFocus={(event) => event.currentTarget.select()}
          onBlur={(event) => {
            const box = event.currentTarget
            // The menu that opened it takes the focus back when it closes.
            if (performance.now() - opened.current < 600) requestAnimationFrame(() => box.focus())
            else onCancel()
          }}
          onKeyDown={(event) => {
            if (event.key === 'Escape') onCancel()
          }}
        />
      </form>
    </li>
  )
}
