import { ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Clock, Pencil, Pin, PinOff, Undo2, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Dialog } from '@/components/dialog'
import type { MenuEntry } from '@/components/menu'
import { TaxonomicPanel } from '@/components/taxonomic/panel'
import { isBoolean, projectInAddress, useStored } from '@/lib/stored'

import { ExpressionForm } from './columns-dialog'
import { codeOf, isAggregate } from './explore'
import type { ColumnKind } from './kinds'

export interface Order {
  /** One of the columns, or null for the usual order. */
  column: string | null
  ascending: boolean
}

interface ColumnMenuProps {
  /** Names the table in what this browser remembers. */
  name: string
  teamId: number
  kind: ColumnKind
  columns: readonly string[]
  /** Both at once, so that a column that is gone is not sorted by any more. */
  onChange: (change: { columns?: string[]; order?: Order }) => void
  order: Order
  /** What the usual order is, to mark the column. */
  usual: Order
  /** Columns that cannot be sorted by. */
  canSort?: (column: string) => boolean
}

const isTexts = (value: unknown) => (Array.isArray(value) && value.every((item) => typeof item === 'string') ? value : undefined)
const NONE: string[] = []
export const isTime = (code: string) => /(?:^|[._$])(?:timestamp|created_at|last_seen(?:_at)?)$/.test(code)

/** What the titles of a table do: sort, change, add, remove and pin columns. */
export function useColumnMenus({ name, teamId, kind, columns, onChange, order, usual, canSort = () => true }: ColumnMenuProps) {
  const [pinned, setPinned] = useStored(`pinned:${projectInAddress()}:${name}`, isTexts, NONE)
  const [isAbsolute, setAbsolute] = useStored('absolute-times', isBoolean, false)
  const [picking, setPicking] = useState<{ title: string; at: number; replaces?: string } | null>(null)

  const now = order.column === null ? usual : order
  const orderOf = (column: string) =>
    now.column !== null && codeOf(now.column) === codeOf(column) ? (now.ascending ? ('ascending' as const) : ('descending' as const)) : undefined
  const isSorted = (column: string) => order.column !== null && codeOf(order.column) === codeOf(column)

  const put = (column: string) => {
    if (!picking) return
    const { at, replaces } = picking
    setPicking(null)
    const others = columns.filter((other) => other !== replaces)
    if (codeOf(column) === '' || others.some((other) => codeOf(other) === codeOf(column))) return
    let next = replaces === undefined ? columns.toSpliced(at, 0, column) : columns.with(at, column)
    // A whole event cannot stand next to a number that was counted over many.
    if (isAggregate(column)) next = next.filter((other) => codeOf(other) !== '*')
    onChange({ columns: next, ...(replaces !== undefined && isSorted(replaces) && { order: { column: null, ascending: false } }) })
  }

  const menuOf = (column: string): MenuEntry[] => {
    const at = columns.indexOf(column)
    const direction = orderOf(column)
    const isPinned = pinned.includes(column)
    const sort = (ascending: boolean) => onChange({ order: { column, ascending } })
    return [
      isTime(codeOf(column)) && {
        label: isAbsolute ? 'Show relative time' : 'Show absolute time',
        icon: <Clock size={14} aria-hidden />,
        onSelect: () => setAbsolute(!isAbsolute),
      },
      {
        label: 'Edit column',
        icon: <Pencil size={14} aria-hidden />,
        onSelect: () => setPicking({ title: 'Edit column', at, replaces: column }),
      },
      canSort(column) && { label: 'Sort ascending', icon: <ArrowUp size={14} aria-hidden />, separator: true, disabled: direction === 'ascending', onSelect: () => sort(true) },
      canSort(column) && { label: 'Sort descending', icon: <ArrowDown size={14} aria-hidden />, disabled: direction === 'descending', onSelect: () => sort(false) },
      isSorted(column) && { label: 'Reset sorting', icon: <Undo2 size={14} aria-hidden />, onSelect: () => onChange({ order: { column: null, ascending: false } }) },
      { label: 'Add column left', icon: <ArrowLeft size={14} aria-hidden />, separator: true, onSelect: () => setPicking({ title: 'Add column left', at }) },
      { label: 'Add column right', icon: <ArrowRight size={14} aria-hidden />, onSelect: () => setPicking({ title: 'Add column right', at: at + 1 }) },
      {
        label: isPinned ? 'Unpin column' : 'Pin column',
        icon: isPinned ? <PinOff size={14} aria-hidden /> : <Pin size={14} aria-hidden />,
        separator: true,
        onSelect: () => setPinned(isPinned ? pinned.filter((other) => other !== column) : [...pinned, column]),
      },
      columns.length > 1 && {
        label: 'Remove column',
        icon: <X size={14} aria-hidden />,
        danger: true,
        separator: true,
        onSelect: () => onChange({ columns: columns.filter((other) => other !== column), ...(isSorted(column) && { order: { column: null, ascending: false } }) }),
      },
    ]
  }

  const dialog: ReactNode = (
    <Dialog open={picking !== null} onOpenChange={(open) => !open && setPicking(null)} title={picking?.title ?? 'Column'}>
      <div className="flex flex-col gap-4">
        <div className="overflow-hidden rounded-md border border-line [&>div]:w-full">
          <TaxonomicPanel teamId={teamId} groups={kind.groups} {...(kind.accept && { accept: kind.accept })} onPick={({ item }) => put(kind.toColumn(item))} />
        </div>
        {picking?.replaces !== undefined && <ExpressionForm value={picking.replaces} onSave={put} />}
      </div>
    </Dialog>
  )
  return { menuOf, orderOf, pinned, isAbsolute, dialog }
}
