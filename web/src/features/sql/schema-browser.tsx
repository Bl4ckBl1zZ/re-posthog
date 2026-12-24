import { ContextMenu as Base } from '@base-ui/react/context-menu'
import { useQuery } from '@tanstack/react-query'
import { Braces, Brackets, Calculator, Calendar, Check, ChevronDown, ChevronRight, CircleHelp, Clock, Copy, Database, Ellipsis, type LucideIcon, Play, Table2, Type } from 'lucide-react'
import { type KeyboardEvent, type ReactNode, useRef, useState } from 'react'

import { IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { POPUP, POPUP_ITEM } from '@/components/popup'
import { usePropertyDefinitions } from '@/components/property-filter/api'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { useSettled } from '@/lib/use-settled'

import { type SchemaColumn, type SchemaTable, schemaQuery } from './api'
import { quoteName } from './node'

interface SchemaBrowserProps {
  teamId: number
  /** Writes a name into the text. */
  onPick: (text: string) => void
  /** Opens a query of a table. */
  onQuery: (table: SchemaTable) => void
}

/** Tables with their columns, properties and the tables next to them. A click on a table opens it, and one on a column writes its name. */
export function SchemaBrowser({ teamId, onPick, onQuery }: SchemaBrowserProps) {
  const schema = useQuery({ ...schemaQuery(teamId), select: (answer) => answer.tables })
  const [search, setSearch] = useState('')
  const settled = useSettled(search.trim().toLowerCase())
  const tree = useRef<HTMLUListElement>(null)
  const { data: tables, error } = schema
  if (error && !tables) return <ErrorState title="Couldn't load your schema" error={error} onRetry={() => void schema.refetch()} />
  if (!tables) return <LoadingState label="Loading tables…" />
  const fits = ({ name }: { name: string }) => name.toLowerCase().includes(settled)
  const shown = tables.filter((table) => fits(table) || table.columns.some(fits) || table.columns.some(isJson))

  /** Up and down go through what is visible, right opens and left closes, as in other trees. */
  const move = (event: KeyboardEvent) => {
    const items = [...(tree.current?.querySelectorAll<HTMLButtonElement>('[data-node]') ?? [])]
    const at = items.indexOf(document.activeElement as HTMLButtonElement)
    if (at < 0) return
    const current = items[at]!
    const isOpen = current.getAttribute('aria-expanded')
    if (event.key === 'ArrowDown') items[at + 1]?.focus()
    else if (event.key === 'ArrowUp') {
      if (at === 0) document.getElementById('sql-schema-search')?.focus()
      else items[at - 1]!.focus()
    } else if (event.key === 'Home') items[0]?.focus()
    else if (event.key === 'End') items.at(-1)?.focus()
    else if (event.key === 'ArrowRight' && isOpen === 'false') current.dispatchEvent(new CustomEvent('toggle-node', { bubbles: true }))
    else if (event.key === 'ArrowLeft') {
      if (isOpen === 'true') current.dispatchEvent(new CustomEvent('toggle-node', { bubbles: true }))
      else current.closest('ul')?.closest('li')?.querySelector<HTMLButtonElement>('[data-node]')?.focus()
    } else return
    event.preventDefault()
  }
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="px-2 pb-2">
        <Input
          id="sql-schema-search"
          type="search"
          aria-label="Search columns and properties"
          placeholder="Search tables and columns"
          value={search}
          onValueChange={setSearch}
          onKeyDown={(event) => {
            if (event.key !== 'ArrowDown') return
            event.preventDefault()
            tree.current?.querySelector<HTMLButtonElement>('[data-node]')?.focus()
          }}
        />
      </div>
      <ul ref={tree} aria-label="Tables" onKeyDown={move} className="min-h-0 flex-1 overflow-y-auto px-1 pb-2">
        {shown.length === 0 && <li className="px-2 py-1 text-muted">No results found</li>}
        {shown.map((table) => (
          <Branch
            // A search shows where it has found something.
            key={`${table.name} ${settled !== '' && table.columns.some(fits)}`}
            startsOpen={settled !== '' && table.columns.some(fits)}
            name={table.name}
            about={table.about}
            search={settled}
            icon={Table2}
            actions={(Item) => (
              <>
                <Item icon={<Play size={14} aria-hidden />} onSelect={() => onQuery(table)}>
                  Query
                </Item>
                <Item icon={<Copy size={14} aria-hidden />} onSelect={() => copyName(table.name)}>
                  Copy table name
                </Item>
              </>
            )}
          >
            {/* Only its name fits, so all of it is of interest. */}
            <Columns teamId={teamId} tables={tables} table={table} prefix="" search={fits(table) && !table.columns.some(fits) ? '' : settled} onPick={onPick} />
          </Branch>
        ))}
      </ul>
    </div>
  )
}

const copyName = (name: string) =>
  void copyText(name).then(
    () => toast.success(`Copied ${name}`),
    () => toast.error('Could not copy'),
  )

const isJson = ({ type }: SchemaColumn) => type === 'JSON'

const ICONS: [RegExp, LucideIcon][] = [
  [/JSON|Map/, Braces],
  [/Array|Tuple/, Brackets],
  [/DateTime/, Clock],
  [/Date/, Calendar],
  [/Int|Float|Decimal|Numeric/, Calculator],
  [/Bool/, Check],
  [/String|UUID|Enum/, Type],
]
const iconOf = (type: string) => ICONS.find(([pattern]) => pattern.test(type))?.[1] ?? CircleHelp

interface ColumnsProps extends Pick<SchemaBrowserProps, 'teamId' | 'onPick'> {
  tables: readonly SchemaTable[]
  table: SchemaTable
  /** Such as `person.` for a table that is reached from another one. */
  prefix: string
  search: string
  groupTypeIndex?: number | null
}

const OWNERS = { events: 'event', persons: 'person', groups: 'group' } as const

function Columns({ tables, table, prefix, search, groupTypeIndex = null, ...rest }: ColumnsProps) {
  const { onPick, teamId } = rest
  const columns = table.columns.filter((column) => isJson(column) || column.name.toLowerCase().includes(search))
  const owner = OWNERS[table.name as keyof typeof OWNERS]
  return (
    <ul className="ml-3 border-l border-line pl-1">
      {columns.map((column) => {
        const text = prefix + quoteName(column.name)
        // Other JSON columns have no list of what is in them.
        if (!isJson(column) || !owner) {
          return <Leaf key={column.name} name={column.name} type={column.type} about={column.about} search={search} onPick={() => onPick(text)} />
        }
        return (
          <Branch key={column.name} name={column.name} about={column.about} search={search} icon={Braces} type={column.type} actions={actionsOf(text, onPick)}>
            <Properties teamId={teamId} owner={owner} group={groupTypeIndex} search={search} onPick={(name) => onPick(`${text}.${quoteName(name)}`)} />
          </Branch>
        )
      })}
      {table.joins.map((join) => {
        const target = tables.find(({ name }) => name === join.table)
        const path = `${prefix}${quoteName(join.name)}`
        return (
          target && (
            <Branch key={join.name} name={join.name} about={`Columns of ${target.name}`} search={search} icon={Database} actions={actionsOf(path, onPick)}>
              <Columns {...rest} tables={tables} table={target} prefix={`${path}.`} search={search} groupTypeIndex={join.group_type_index} />
            </Branch>
          )
        )
      })}
    </ul>
  )
}

const actionsOf = (text: string, onPick: (text: string) => void) => (Item: ItemType) => (
  <>
    <Item icon={<Play size={14} aria-hidden />} onSelect={() => onPick(text)}>
      Insert into query
    </Item>
    <Item icon={<Copy size={14} aria-hidden />} onSelect={() => copyName(text)}>
      Copy name
    </Item>
  </>
)

interface PropertiesProps {
  teamId: number
  owner: 'event' | 'person' | 'group'
  group: number | null
  search: string
  onPick: (name: string) => void
}

function Properties({ teamId, owner, group, search, onPick }: PropertiesProps) {
  const { data, error } = usePropertyDefinitions(teamId, owner, search, group)
  const note = error ? error.message : !data ? 'Loading…' : data.length === 0 ? (search === '' ? 'No properties found' : 'No matching properties') : null
  return (
    <ul className="ml-3 border-l border-line pl-1">
      {note && <li className="px-1.5 py-1 text-xs text-muted">{note}</li>}
      {data?.map(({ id, name, property_type }) => (
        <Leaf key={id} name={name} type={property_type ?? 'String'} search={search} onPick={() => onPick(name)} />
      ))}
    </ul>
  )
}

const ITEM = 'flex h-7 min-w-0 flex-1 items-center gap-1.5 rounded-sm px-1.5 text-left text-xs hover:bg-sunken focus-visible:bg-sunken pointer-coarse:h-9'

/** A name with the part that was searched for. */
function Found({ name, search }: { name: string; search: string }) {
  const at = search === '' ? -1 : name.toLowerCase().indexOf(search)
  if (at < 0) return <span className="min-w-0 truncate font-mono">{name}</span>
  return (
    <span className="min-w-0 truncate font-mono">
      {name.slice(0, at)}
      <mark className="rounded-xs bg-warning-soft text-inherit">{name.slice(at, at + search.length)}</mark>
      {name.slice(at + search.length)}
    </span>
  )
}

interface LeafProps {
  name: string
  type: string
  about?: string
  search: string
  onPick: () => void
}

function Leaf({ name, type, about, search, onPick }: LeafProps) {
  const Icon = iconOf(type)
  return (
    <li className="flex pl-6">
      <button type="button" data-node title={about ? `${name}: ${about}` : name} onClick={onPick} className={ITEM}>
        <Icon size={13} aria-hidden className="shrink-0 text-muted" />
        <Found name={name} search={search} />
        <span className="ml-auto shrink-0 text-muted">{type}</span>
      </button>
    </li>
  )
}

type ItemType = (props: { icon: ReactNode; children: ReactNode; onSelect: () => void }) => ReactNode

function ContextItem({ icon, children, onSelect }: Parameters<ItemType>[0]) {
  return (
    <Base.Item onClick={onSelect} className={POPUP_ITEM}>
      {icon}
      {children}
    </Base.Item>
  )
}

interface BranchProps {
  name: string
  about: string
  type?: string
  icon: LucideIcon
  search: string
  startsOpen?: boolean
  /** The entries of its menu, for the button and for a right click. */
  actions: (Item: ItemType) => ReactNode
  children: ReactNode
}

function Branch({ name, about, type, icon: Icon, search, startsOpen = false, actions, children }: BranchProps) {
  const [open, setOpen] = useState(startsOpen)
  const Arrow = open ? ChevronDown : ChevronRight
  /** The arrow keys of the tree. */
  const listen = (node: HTMLButtonElement | null) => {
    if (!node) return
    const toggle = () => setOpen((before) => !before)
    node.addEventListener('toggle-node', toggle)
    return () => node.removeEventListener('toggle-node', toggle)
  }
  return (
    <li>
      <Base.Root>
        <Base.Trigger render={<div />} className="group/node flex items-center">
          <button ref={listen} type="button" data-node aria-expanded={open} title={about === '' ? name : `${name}: ${about}`} onClick={() => setOpen(!open)} className={ITEM}>
            <Arrow size={14} aria-hidden className="shrink-0 text-muted" />
            <Icon size={13} aria-hidden className="shrink-0 text-muted" />
            <Found name={name} search={search} />
            {type && <span className="ml-auto shrink-0 text-muted">{type}</span>}
          </button>
          <span className={cx('shrink-0 opacity-0 group-hover/node:opacity-100 focus-within:opacity-100 has-data-popup-open:opacity-100 pointer-coarse:opacity-100')}>
            <Menu trigger={<IconButton size="sm" label={`More for ${name}`} icon={<Ellipsis size={14} aria-hidden />} />}>{actions(MenuItem)}</Menu>
          </span>
        </Base.Trigger>
        <Base.Portal>
          <Base.Positioner className="z-50">
            <Base.Popup className={cx(POPUP, 'min-w-48 p-1')}>{actions(ContextItem)}</Base.Popup>
          </Base.Positioner>
        </Base.Portal>
      </Base.Root>
      {open && children}
    </li>
  )
}
