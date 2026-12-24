import { Database, GripVertical, Pencil, User, X, Zap } from 'lucide-react'
import { type KeyboardEvent, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Checkbox } from '@/components/switch'
import { TaxonomicPanel } from '@/components/taxonomic/panel'
import { cx } from '@/lib/cx'

import { codeOf } from './explore'
import type { ColumnKind } from './kinds'

/** Keeps the columns for everybody in the project. */
export interface ProjectDefault {
  label: string
  /** Why it cannot be used, for example without the rights. Then it is not shown. */
  isAllowed: boolean
  save: (columns: string[]) => Promise<unknown>
}

interface ColumnsDialogProps {
  teamId: number
  kind: ColumnKind
  open: boolean
  onClose: () => void
  columns: readonly string[]
  defaults: readonly string[]
  onSave: (columns: string[]) => void
  forAll?: ProjectDefault | undefined
}

/** Chooses what a table shows, and in which order. */
export function ColumnsDialog({ open, onClose, ...props }: ColumnsDialogProps) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()} size="lg" title="Configure columns">
      <Chooser {...props} onClose={onClose} />
    </Dialog>
  )
}

function Chooser({ teamId, kind, columns: current, defaults, onSave, forAll, onClose }: Omit<ColumnsDialogProps, 'open'>) {
  const [columns, setColumns] = useState([...current])
  const [dragged, setDragged] = useState<number | null>(null)
  const [editing, setEditing] = useState<string | null>(null)
  const [isForAll, setForAll] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const [isSaving, setSaving] = useState(false)
  const has = (column: string) => columns.some((other) => codeOf(other) === codeOf(column))
  const move = (from: number, to: number) => {
    const column = columns[from]
    if (column === undefined || to < 0 || to >= columns.length) return
    setColumns(columns.toSpliced(from, 1).toSpliced(to, 0, column))
  }
  const onKey = (event: KeyboardEvent, index: number) => {
    const by = event.key === 'ArrowUp' ? -1 : event.key === 'ArrowDown' ? 1 : 0
    if (by === 0) return
    event.preventDefault()
    move(index, by + index)
  }
  const save = async () => {
    setProblem(null)
    if (isForAll && forAll) {
      setSaving(true)
      try {
        await forAll.save(columns)
      } catch (error) {
        setProblem(error instanceof Error ? error.message : 'The columns could not be saved.')
        return
      } finally {
        setSaving(false)
      }
    }
    onSave(columns)
    onClose()
  }
  return (
    <div className="flex flex-col gap-4">
      <div className="grid gap-4 md:grid-cols-2">
        <section aria-label="Visible columns" className="min-w-0">
          <h3 className="mb-2 font-medium">
            Visible columns ({columns.length}) <span className="font-normal text-muted">- Drag to reorder</span>
          </h3>
          <ul aria-label="Chosen columns" className="flex max-h-88 flex-col gap-1 overflow-y-auto">
            {columns.map((column, index) => {
              const title = kind.titleOf(column)
              return (
                <li
                  key={column}
                  onDragOver={(event) => {
                    if (dragged === null) return
                    event.preventDefault()
                    if (dragged !== index) {
                      move(dragged, index)
                      setDragged(index)
                    }
                  }}
                  onDrop={(event) => event.preventDefault()}
                  className={cx('rounded-md border border-line bg-surface', dragged === index && 'opacity-50')}
                >
                  <div className="flex h-9 items-center gap-1.5 pr-1 pl-1">
                    <button
                      type="button"
                      draggable
                      aria-label={`Move ${title}`}
                      title="Drag, or use the arrow keys"
                      onDragStart={(event) => {
                        event.dataTransfer.effectAllowed = 'move'
                        event.dataTransfer.setData('text/plain', column)
                        setDragged(index)
                      }}
                      onDragEnd={() => setDragged(null)}
                      onKeyDown={(event) => onKey(event, index)}
                      className="flex h-7 w-5 shrink-0 cursor-grab items-center justify-center rounded-sm text-muted hover:text-text"
                    >
                      <GripVertical size={14} aria-hidden />
                    </button>
                    <KindIcon code={codeOf(column)} />
                    <span className="min-w-0 flex-1 truncate" title={codeOf(column)}>
                      {title}
                    </span>
                    <IconButton size="sm" label={`Edit ${title}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(editing === column ? null : column)} />
                    <IconButton
                      size="sm"
                      label={`Remove ${title}`}
                      icon={<X size={14} aria-hidden />}
                      disabled={columns.length === 1}
                      onClick={() => setColumns(columns.toSpliced(index, 1))}
                    />
                  </div>
                  {editing === column && (
                    <div className="border-t border-line p-2">
                      <ExpressionForm
                        value={column}
                        onSave={(next) => {
                          setEditing(null)
                          if (next === column || !has(next) || codeOf(next) === codeOf(column)) setColumns(columns.with(index, next))
                        }}
                      />
                    </div>
                  )}
                </li>
              )
            })}
          </ul>
        </section>
        <section aria-label="Available columns" className="min-w-0">
          <h3 className="mb-2 font-medium">Available columns</h3>
          <div className="overflow-hidden rounded-md border border-line [&>div]:w-full">
            <TaxonomicPanel
              teamId={teamId}
              groups={kind.groups}
              accept={(item) => (kind.accept?.(item) ?? true) && !has(kind.toColumn(item))}
              onPick={({ item }) => {
                const column = kind.toColumn(item)
                if (codeOf(column) !== '' && !has(column)) setColumns([...columns, column])
              }}
            />
          </div>
        </section>
      </div>
      {problem !== null && (
        <p role="alert" className="text-danger">
          {problem}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-3">
        <Button onClick={() => setColumns([...defaults])}>Reset to defaults</Button>
        {forAll?.isAllowed && <Checkbox label={forAll.label} checked={isForAll} onChange={setForAll} />}
        <span className="flex-1" />
        <DialogActions>
          <Button onClick={onClose}>Close</Button>
          <Button variant="primary" loading={isSaving} onClick={() => void save()}>
            Save
          </Button>
        </DialogActions>
      </div>
    </div>
  )
}

function KindIcon({ code }: { code: string }) {
  const Icon = code.startsWith('person') ? User : /^(event$|properties\.)/.test(code) ? Zap : Database
  return <Icon size={14} aria-hidden className="shrink-0 text-muted" />
}

export function ExpressionForm({ value, onSave }: { value: string; onSave: (column: string) => void }) {
  const [text, setText] = useState(value)
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(event) => {
        event.preventDefault()
        event.stopPropagation()
        if (codeOf(text) !== '') onSave(text.trim())
      }}
    >
      <TextField label="SQL expression" mono autoFocus value={text} onValueChange={setText} hint="With a title behind two dashes: upper(event) -- Loud name" />
      <div>
        <Button size="sm" type="submit" disabled={codeOf(text) === ''}>
          Use this
        </Button>
      </div>
    </form>
  )
}
