import { Columns3, GripVertical, Plus, X } from 'lucide-react'
import { type PointerEvent, useCallback, useState } from 'react'

import { cx } from '@/lib/cx'
import { projectInAddress, useStored } from '@/lib/stored'

import { Button, IconButton } from './button'
import { Dialog, DialogActions } from './dialog'
import { Input } from './field'
import type { Column } from './table'

export interface ColumnChoice {
  /** Names the table, such as `events`. */
  key: string
  /** The columns at the start, in their order. All if missing. */
  defaults?: string[]
}

interface Chosen {
  /** `null` as long as nobody has chosen. */
  shown: string[] | null
  widths: Record<string, number>
}

const NOTHING: Chosen = { shown: null, widths: {} }
const MIN_WIDTH = 48

function check(value: unknown): Chosen | undefined {
  if (typeof value !== 'object' || value === null) return undefined
  const { shown, widths } = value as Partial<Record<keyof Chosen, unknown>>
  const ids = Array.isArray(shown) ? shown.filter((id: unknown): id is string => typeof id === 'string') : []
  const pairs = typeof widths === 'object' && widths !== null ? Object.entries(widths) : []
  return {
    shown: ids.length > 0 ? ids : null,
    widths: Object.fromEntries(pairs.filter((pair): pair is [string, number] => typeof pair[1] === 'number' && pair[1] >= MIN_WIDTH)),
  }
}

/** The columns that a person has chosen, in their order. Kept for each project in this browser. */
export function useColumnChoice<Row>(columns: readonly Column<Row>[], choice: ColumnChoice | undefined) {
  const [chosen, setChosen] = useStored(`columns:${projectInAddress()}:${choice?.key ?? ''}`, check, NOTHING)
  const setWidth = useCallback(
    (id: string, width: number | undefined) => {
      const { [id]: _before, ...rest } = chosen.widths
      setChosen({ ...chosen, widths: width === undefined ? rest : { ...rest, [id]: Math.max(MIN_WIDTH, Math.round(width)) } })
    },
    [chosen, setChosen],
  )
  if (!choice) return { columns, widths: NOTHING.widths, setWidth: undefined, shown: [], setShown: undefined }
  const find = (ids: readonly string[]) => ids.flatMap((id) => columns.find((column) => column.id === id) ?? [])
  const usual = choice.defaults ? find(choice.defaults) : columns
  const own = chosen.shown ? find(chosen.shown) : usual
  // Those that were chosen may be gone, for example after an update.
  const shown = own.length > 0 ? own : usual
  return {
    columns: shown,
    widths: chosen.widths,
    setWidth,
    shown: shown.map(({ id }) => id),
    setShown: (ids: string[] | null) => setChosen({ ...chosen, shown: ids }),
  }
}

/** The right edge of a header, which makes the column wider. A double click gives it back its own width. */
export function ResizeHandle({ onResize }: { onResize: (width: number | undefined) => void }) {
  const start = (event: PointerEvent<HTMLSpanElement>) => {
    const header = event.currentTarget.closest('th')
    if (!header || event.button !== 0) return
    event.preventDefault()
    event.stopPropagation()
    const handle = event.currentTarget
    const from = event.clientX
    const width = header.getBoundingClientRect().width
    let next = width
    const onMove = (move: globalThis.PointerEvent) => {
      next = Math.max(MIN_WIDTH, width + move.clientX - from)
      // Only the header, until it is let go: the rows follow it.
      header.style.width = header.style.minWidth = header.style.maxWidth = `${next}px`
    }
    const onEnd = () => {
      handle.removeEventListener('pointermove', onMove)
      handle.removeEventListener('pointerup', onEnd)
      handle.removeEventListener('pointercancel', onEnd)
      if (next !== width) onResize(next)
    }
    handle.setPointerCapture(event.pointerId)
    handle.addEventListener('pointermove', onMove)
    handle.addEventListener('pointerup', onEnd)
    handle.addEventListener('pointercancel', onEnd)
  }
  return (
    <span
      aria-hidden
      title="Drag to resize, double-click to reset"
      onPointerDown={start}
      onDoubleClick={(event) => {
        event.stopPropagation()
        onResize(undefined)
      }}
      className="absolute inset-y-1 right-0 w-1.5 cursor-col-resize touch-none border-r-2 border-line hover:border-accent"
    />
  )
}

interface ColumnsButtonProps<Row> {
  columns: readonly Column<Row>[]
  shown: string[]
  onChange: (ids: string[] | null) => void
}

/** Opens the choice of columns: those that are shown at the left, in their order, and the others at the right. */
export function ColumnsButton<Row>({ columns, shown, onChange }: ColumnsButtonProps<Row>) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <Button size="sm" icon={<Columns3 size={14} aria-hidden />} onClick={() => setOpen(true)}>
        Configure columns
      </Button>
      <Dialog open={open} onOpenChange={setOpen} title="Configure columns" size="lg">
        <ColumnsForm
          columns={columns}
          shown={shown}
          onSave={(ids) => {
            onChange(ids)
            setOpen(false)
          }}
          onCancel={() => setOpen(false)}
        />
      </Dialog>
    </>
  )
}

function ColumnsForm<Row>({ columns, shown, onSave, onCancel }: Omit<ColumnsButtonProps<Row>, 'onChange'> & {
  onSave: (ids: string[] | null) => void
  onCancel: () => void
}) {
  const [ids, setIds] = useState(shown)
  const [search, setSearch] = useState('')
  const [dragged, setDragged] = useState<number | null>(null)
  const nameOf = (id: string) => columns.find((column) => column.id === id)?.header || id
  const others = columns.filter(({ id, header }) => !ids.includes(id) && `${header} ${id}`.toLowerCase().includes(search.trim().toLowerCase()))
  const move = (from: number, to: number) => {
    const id = ids[from]
    if (id !== undefined && to >= 0 && to < ids.length) setIds(ids.toSpliced(from, 1).toSpliced(to, 0, id))
  }
  return (
    <div className="flex flex-col gap-4">
      <div className="grid gap-4 sm:grid-cols-2">
        <section aria-label="Visible columns" className="min-w-0">
          <h3 className="flex h-8 items-center font-semibold">Visible columns ({ids.length})</h3>
          <p className="pb-2 text-xs text-muted">Drag to reorder, or use the arrow keys on the handle.</p>
          <ul className="flex max-h-80 flex-col gap-1 overflow-y-auto">
            {ids.map((id, index) => (
              <li
                key={id}
                onDragOver={(event) => {
                  if (dragged === null) return
                  event.preventDefault()
                  if (dragged === index) return
                  move(dragged, index)
                  setDragged(index)
                }}
                className={cx('flex h-8 shrink-0 items-center gap-1 rounded-md border border-line bg-surface pr-1', dragged === index && 'opacity-50')}
              >
                <button
                  type="button"
                  draggable
                  aria-label={`Move ${nameOf(id)}`}
                  onDragStart={(event) => {
                    event.dataTransfer.effectAllowed = 'move'
                    event.dataTransfer.setData('text/plain', id)
                    setDragged(index)
                  }}
                  onDragEnd={() => setDragged(null)}
                  onKeyDown={(event) => {
                    const step = event.key === 'ArrowUp' ? -1 : event.key === 'ArrowDown' ? 1 : 0
                    if (step === 0) return
                    event.preventDefault()
                    move(index, index + step)
                  }}
                  className="flex h-full cursor-grab items-center px-1.5 text-muted"
                >
                  <GripVertical size={14} aria-hidden />
                </button>
                <span className="min-w-0 flex-1 truncate">{nameOf(id)}</span>
                <IconButton
                  size="sm"
                  label={`Hide ${nameOf(id)}`}
                  icon={<X size={14} aria-hidden />}
                  disabledReason={ids.length === 1 ? 'One column has to stay' : undefined}
                  onClick={() => setIds(ids.filter((other) => other !== id))}
                />
              </li>
            ))}
          </ul>
        </section>
        <section aria-label="Available columns" className="min-w-0">
          <h3 className="flex h-8 items-center font-semibold">Available columns</h3>
          <div className="pb-2">
            <Input aria-label="Search columns" type="search" placeholder="Search" value={search} onValueChange={setSearch} />
          </div>
          <ul className="flex max-h-80 flex-col gap-1 overflow-y-auto">
            {others.map(({ id }) => (
              <li key={id}>
                <button
                  type="button"
                  aria-label={`Show ${nameOf(id)}`}
                  onClick={() => setIds([...ids, id])}
                  className="flex h-8 w-full items-center gap-2 rounded-md px-2 text-left hover:bg-sunken"
                >
                  <Plus size={14} className="shrink-0 text-muted" aria-hidden />
                  <span className="truncate">{nameOf(id)}</span>
                </button>
              </li>
            ))}
            {others.length === 0 && <li className="px-2 py-1.5 text-muted">{search === '' ? 'All columns are shown.' : 'Nothing found.'}</li>}
          </ul>
        </section>
      </div>
      <DialogActions>
        <span className="mr-auto">
          <Button variant="ghost" onClick={() => onSave(null)}>
            Reset to defaults
          </Button>
        </span>
        <Button onClick={onCancel}>Close</Button>
        <Button variant="primary" onClick={() => onSave(ids)}>
          Save
        </Button>
      </DialogActions>
    </div>
  )
}
