import { GripVertical, Plus, Trash2 } from 'lucide-react'
import { createContext, type DragEvent, type ReactNode, use, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { TextField } from '@/components/field'
import { Select } from '@/components/select'
import { cx } from '@/lib/cx'

import {
  asGroup,
  changeAt,
  type Condition,
  conditionsOf,
  EMPTY_CONDITION,
  type FilterNode,
  type Group,
  isGroup,
  MAX_CONDITIONS,
  MAX_DEPTH,
  movePart,
  type Path,
} from './event-filter'

const FIELDS = [
  { value: 'event_name', label: 'Event name' },
  { value: 'distinct_id', label: 'Distinct ID' },
] as const
const OPERATORS = [
  { value: 'exact', label: 'equals' },
  { value: 'contains', label: 'contains' },
] as const
const WORDS = [
  { value: 'and', label: 'AND' },
  { value: 'or', label: 'OR' },
] as const

const DEEPEST = `Groups go at most ${MAX_DEPTH} levels deep`

interface Editor {
  change: (path: Path, change: (node: FilterNode) => FilterNode | null) => void
  move: (from: Path, group: Path, index: number) => void
  dragged: Path | null
  setDragged: (path: Path | null) => void
  /** How many conditions there are in all. */
  count: number
  disabled: boolean
  /** Marks conditions without a value. */
  marks: boolean
}

const EditorContext = createContext<Editor | null>(null)

function useEditor(): Editor {
  const editor = use(EditorContext)
  if (!editor) throw new Error('This is a part of FilterEditor')
  return editor
}

interface FilterEditorProps {
  tree: Group
  onChange: (tree: Group) => void
  disabled: boolean
  marks: boolean
}

/** Groups of conditions in each other. Parts can be dragged, or moved with the arrow keys on their handle. */
export function FilterEditor({ tree, onChange, disabled, marks }: FilterEditorProps) {
  const [dragged, setDragged] = useState<Path | null>(null)
  const editor: Editor = {
    change: (path, change) => onChange(asGroup(changeAt(tree, path, change))),
    move: (from, group, index) => onChange(movePart(tree, from, group, index)),
    dragged,
    setDragged,
    count: conditionsOf(tree).length,
    disabled,
    marks,
  }
  return (
    <EditorContext value={editor}>
      <div role="group" aria-label="Drop events matching" className="rounded-md border border-line bg-surface p-3">
        <GroupPart node={tree} path={[]} name="" />
      </div>
    </EditorContext>
  )
}

interface PartProps {
  path: Path
  /** Its place for people, as in "2.1". Empty for the outermost group. */
  name: string
}

function Remove({ path, name }: PartProps) {
  const { change, disabled } = useEditor()
  if (disabled || path.length === 0) return null
  return <IconButton size="sm" label={`Remove ${name}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => change(path, () => null)} />
}

function Part({ node, ...place }: PartProps & { node: FilterNode }): ReactNode {
  if (node.type === 'condition') return <ConditionPart node={node} {...place} />
  if (isGroup(node)) return <GroupPart node={node} {...place} />
  return <NotPart node={node} {...place} />
}

function ConditionPart({ node, path, name }: PartProps & { node: Condition }) {
  const { change, disabled, marks } = useEditor()
  const edit = (next: Partial<Condition>) => change(path, () => ({ ...node, ...next }))
  return (
    <div role="group" aria-label={`Condition ${name}`} className="flex flex-wrap items-center gap-2 py-1 sm:flex-nowrap">
      <Select inline aria-label="Field" options={FIELDS} value={node.field} onChange={(field) => edit({ field })} disabled={disabled} />
      <Select inline aria-label="Operator" options={OPERATORS} value={node.operator} onChange={(operator) => edit({ operator })} disabled={disabled} />
      <div className="min-w-32 flex-1">
        <TextField
          hideLabel
          label="Value"
          placeholder="Value…"
          maxLength={400}
          error={marks && node.value.trim() === '' ? 'Enter a value' : undefined}
          value={node.value}
          onValueChange={(value) => edit({ value })}
          disabled={disabled}
        />
      </div>
      <Remove path={path} name={`condition ${name}`} />
    </div>
  )
}

function NotPart({ node, path, name }: PartProps & { node: Extract<FilterNode, { type: 'not' }> }) {
  const { change, disabled } = useEditor()
  return (
    <div className="flex flex-col gap-1 border-l-2 border-danger py-1 pl-3">
      <div className="flex items-center gap-2">
        <span className="text-xs font-semibold text-danger">NOT</span>
        {!disabled && (
          <Button size="sm" onClick={() => change(path, () => node.child)}>
            Remove NOT
          </Button>
        )}
        <Remove path={path} name={`NOT ${name}`} />
      </div>
      <Part node={node.child} path={[...path, 'child']} name={name} />
    </div>
  )
}

function GroupPart({ node, path, name }: PartProps & { node: Group }) {
  const { change, move, dragged, setDragged, count, disabled } = useEditor()
  const [isOver, setIsOver] = useState(false)
  const depth = path.length
  const full = count >= MAX_CONDITIONS ? `Use at most ${MAX_CONDITIONS} conditions` : undefined
  const add = (child: FilterNode) => change(path, () => ({ ...node, children: [...node.children, child] }))
  const over = (event: DragEvent) => {
    if (dragged === null) return
    event.preventDefault()
    // Only the innermost group takes it.
    event.stopPropagation()
    setIsOver(true)
  }
  const drop = (event: DragEvent, index: number) => {
    if (dragged === null) return
    event.preventDefault()
    event.stopPropagation()
    move(dragged, path, index)
    setDragged(null)
    setIsOver(false)
  }
  return (
    <div
      role="group"
      aria-label={name === '' ? 'All conditions' : `Group ${name}`}
      className={cx('flex rounded-sm', isOver && dragged !== null && 'bg-sunken')}
      onDragOver={over}
      onDragLeave={() => setIsOver(false)}
      onDrop={(event) => drop(event, node.children.length)}
    >
      <div className={cx('w-0.5 shrink-0 rounded-full', node.type === 'and' ? 'bg-accent' : 'bg-warning')} />
      <div className="flex min-w-0 flex-1 flex-col gap-1 py-1 pl-2">
        <div className="flex items-center gap-2">
          <Select inline aria-label="How the parts are joined" options={WORDS} value={node.type} onChange={(type) => change(path, () => ({ ...node, type }))} disabled={disabled} />
          {!disabled && (
            <Button
              size="sm"
              disabledReason={depth >= MAX_DEPTH - 1 ? DEEPEST : undefined}
              onClick={() => change(path, () => ({ type: 'not', child: node }))}
            >
              Negate
            </Button>
          )}
          <Remove path={path} name={`group ${name}`} />
        </div>
        {node.children.map((child, index) => {
          const own = [...path, index]
          const place = name === '' ? String(index + 1) : `${name}.${index + 1}`
          return (
            <div key={index} className="flex items-start gap-1" onDrop={(event) => drop(event, index)}>
              {!disabled && (
                <button
                  type="button"
                  draggable
                  aria-label={`Move part ${place}`}
                  aria-description="Drag it, or use the arrow keys"
                  className="mt-2 shrink-0 cursor-grab rounded-sm text-muted hover:text-text"
                  onDragStart={(event) => {
                    event.stopPropagation()
                    // Firefox drags nothing without data.
                    event.dataTransfer.setData('text/plain', place)
                    event.dataTransfer.effectAllowed = 'move'
                    setDragged(own)
                  }}
                  onDragEnd={() => setDragged(null)}
                  onKeyDown={(event) => {
                    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
                    event.preventDefault()
                    // A part goes before the one that is at the index, so down means past the next one.
                    if (event.key === 'ArrowUp' && index > 0) move(own, path, index - 1)
                    if (event.key === 'ArrowDown' && index < node.children.length - 1) move(own, path, index + 2)
                  }}
                >
                  <GripVertical size={16} aria-hidden />
                </button>
              )}
              <div className="min-w-0 flex-1">
                <Part node={child} path={own} name={place} />
              </div>
            </div>
          )
        })}
        {!disabled && (
          <div className="flex gap-2">
            <Button
              size="sm"
              icon={<Plus size={14} aria-hidden />}
              disabledReason={full ?? (depth >= MAX_DEPTH ? DEEPEST : undefined)}
              onClick={() => add({ ...EMPTY_CONDITION })}
            >
              Add condition
            </Button>
            <Button
              size="sm"
              icon={<Plus size={14} aria-hidden />}
              disabledReason={full ?? (depth >= MAX_DEPTH - 1 ? DEEPEST : undefined)}
              onClick={() => add({ type: 'and', children: [{ ...EMPTY_CONDITION }] })}
            >
              Add group
            </Button>
          </div>
        )}
      </div>
    </div>
  )
}
