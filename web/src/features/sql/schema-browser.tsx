import { useQuery } from '@tanstack/react-query'
import { ChevronDown, ChevronRight, Table2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Input } from '@/components/field'
import { usePropertyDefinitions } from '@/components/property-filter/api'
import { ErrorState, LoadingState } from '@/components/states'
import { useSettled } from '@/lib/use-settled'

import { type SchemaColumn, type SchemaTable, schemaQuery } from './api'
import { quoteName } from './node'

interface SchemaBrowserProps {
  teamId: number
  /** Writes a name into the text. */
  onPick: (text: string) => void
}

/** Tables with their columns, properties and the tables next to them. A click writes the name. */
export function SchemaBrowser({ teamId, onPick }: SchemaBrowserProps) {
  const schema = useQuery({ ...schemaQuery(teamId), select: (answer) => answer.tables })
  const [search, setSearch] = useState('')
  const settled = useSettled(search.trim().toLowerCase())
  const { data: tables, error } = schema
  if (error && !tables) return <ErrorState error={error} onRetry={() => void schema.refetch()} />
  if (!tables) return <LoadingState label="Loading tables…" />
  const fits = ({ name }: { name: string }) => name.toLowerCase().includes(settled)
  const shown = tables.filter((table) => fits(table) || table.columns.some(fits) || table.columns.some(isJson))
  return (
    <div className="flex min-h-0 flex-col gap-2">
      <Input aria-label="Search columns and properties" placeholder="Search columns and properties" value={search} onValueChange={setSearch} />
      <ul className="min-w-0">
        {shown.map((table) => (
          <Branch key={table.name} name={table.name} about={table.about} icon={<Table2 size={14} aria-hidden />} onPick={() => onPick(table.name)}>
            <Columns teamId={teamId} tables={tables} table={table} prefix="" search={settled} onPick={onPick} />
          </Branch>
        ))}
      </ul>
    </div>
  )
}

const isJson = ({ type }: SchemaColumn) => type === 'JSON'

interface ColumnsProps extends SchemaBrowserProps {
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
          return <Leaf key={column.name} name={column.name} type={column.type} about={column.about} onPick={() => onPick(text)} />
        }
        return (
          <Branch key={column.name} name={column.name} about={column.about} onPick={() => onPick(text)}>
            <Properties teamId={teamId} owner={owner} group={groupTypeIndex} search={search} onPick={(name) => onPick(`${text}.${quoteName(name)}`)} />
          </Branch>
        )
      })}
      {table.joins.map((join) => {
        const target = tables.find(({ name }) => name === join.table)
        const path = `${prefix}${quoteName(join.name)}`
        return (
          target && (
            <Branch key={join.name} name={join.name} about={`Columns of ${target.name}`} onPick={() => onPick(path)}>
              <Columns {...rest} tables={tables} table={target} prefix={`${path}.`} search={search} groupTypeIndex={join.group_type_index} />
            </Branch>
          )
        )
      })}
    </ul>
  )
}

interface PropertiesProps {
  teamId: number
  owner: 'event' | 'person' | 'group'
  group: number | null
  search: string
  onPick: (name: string) => void
}

function Properties({ teamId, owner, group, search, onPick }: PropertiesProps) {
  const { data, error } = usePropertyDefinitions(teamId, owner, search, group)
  const note = error ? error.message : !data ? 'Loading…' : data.length === 0 ? 'No properties found' : null
  return (
    <ul className="ml-3 border-l border-line pl-1">
      {note && <li className="px-1.5 py-1 text-xs text-muted">{note}</li>}
      {data?.map(({ id, name, property_type }) => (
        <Leaf key={id} name={name} type={property_type ?? 'String'} onPick={() => onPick(name)} />
      ))}
    </ul>
  )
}

const ITEM = 'flex h-6 min-w-0 flex-1 items-center gap-1.5 rounded-sm px-1.5 text-left font-mono text-xs hover:bg-sunken pointer-coarse:h-8'

function Leaf({ name, type, about, onPick }: { name: string; type: string; about?: string; onPick: () => void }) {
  return (
    <li className="flex">
      <button type="button" title={about ?? name} onClick={onPick} className={ITEM}>
        <span className="min-w-0 flex-1 truncate">{name}</span>
        <span className="shrink-0 font-sans text-muted">{type}</span>
      </button>
    </li>
  )
}

interface BranchProps {
  name: string
  about: string
  icon?: ReactNode
  onPick: () => void
  children: ReactNode
}

function Branch({ name, about, icon, onPick, children }: BranchProps) {
  const [open, setOpen] = useState(false)
  const Arrow = open ? ChevronDown : ChevronRight
  return (
    <li>
      <div className="flex items-center">
        <button
          type="button"
          aria-expanded={open}
          aria-label={`Show what is in ${name}`}
          onClick={() => setOpen(!open)}
          className="flex size-6 shrink-0 items-center justify-center rounded-sm text-muted hover:bg-sunken hover:text-text pointer-coarse:size-8"
        >
          <Arrow size={14} aria-hidden />
        </button>
        <button type="button" title={about} onClick={onPick} className={ITEM}>
          {icon}
          <span className="min-w-0 truncate">{name}</span>
        </button>
      </div>
      {open && children}
    </li>
  )
}
