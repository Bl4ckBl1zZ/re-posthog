import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, GripVertical, Plus, Scale, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Field, Input, TextArea } from '@/components/field'
import { cx } from '@/lib/cx'

import { Percentage } from './conditions'
import { JsonField } from './json-field'
import { letterOf, Mark } from './lettermark'
import { evenShares, type FlagForm } from './model'

export type FormVariant = FlagForm['variants'][number]

interface VariantsEditorProps {
  variants: FormVariant[]
  onChange: (variants: FormVariant[]) => void
  problems: Record<number, string>
  /** About all shares together. */
  sumProblem?: string | undefined
  /** An experiment compares with the first one, which stays where it is and keeps its key. */
  fixedFirst?: boolean
  withPayload?: boolean
}

/** The versions of a flag, as closed boxes that open one by one. */
export function VariantsEditor({ variants, onChange, problems, sumProblem, fixedFirst = false, withPayload = true }: VariantsEditorProps) {
  const [open, setOpen] = useState<boolean[]>(() => variants.map(() => true))
  const [removing, setRemoving] = useState<number | null>(null)
  const [dragged, setDragged] = useState<number | null>(null)
  const isOpen = (index: number) => open[index] === true || problems[index] !== undefined
  const states = variants.map((_, index) => isOpen(index))
  const first = fixedFirst ? 1 : 0
  const move = (from: number, to: number) => {
    const [variant, state] = [variants[from], states[from]]
    if (!variant || state === undefined || from < first || to < first || to >= variants.length || from === to) return
    onChange(variants.toSpliced(from, 1).toSpliced(to, 0, variant))
    setOpen(states.toSpliced(from, 1).toSpliced(to, 0, state))
  }
  const replace = (index: number, next: Partial<FormVariant>) => {
    const before = variants[index]
    if (before) onChange(variants.with(index, { ...before, ...next }))
  }
  const share = () => {
    const shares = evenShares(variants.length)
    onChange(variants.map((variant, index) => ({ ...variant, rollout_percentage: shares[index] ?? 0 })))
  }
  const add = () => {
    const names = new Set(variants.map(({ key }) => key))
    let number = variants.length
    while (names.has(`test-${number}`)) number += 1
    // Shares that somebody has set stay as they are. The new one gets what is left.
    const left = 100 - variants.reduce((sum, variant) => sum + (variant.rollout_percentage || 0), 0)
    const rollout = Math.max(0, Number(left.toFixed(2)))
    onChange([...variants, { key: `test-${number}`, name: '', rollout_percentage: rollout, payload: '' }])
    setOpen([...states, true])
  }
  const target = removing === null ? undefined : variants[removing]
  return (
    <div className="flex flex-col items-start gap-2">
      <div className="flex w-full flex-wrap items-center justify-between gap-2">
        <span className="font-medium">Variants</span>
        <span className="flex items-center gap-1">
          {states.includes(false) && variants.length > 1 && (
            <Button size="sm" variant="ghost" onClick={() => setOpen(variants.map(() => true))}>
              Expand all
            </Button>
          )}
          {states.includes(true) && (
            <Button size="sm" variant="ghost" onClick={() => setOpen(variants.map(() => false))}>
              Collapse all
            </Button>
          )}
          <IconButton size="sm" label="Distribute rollout percentages equally" icon={<Scale size={14} aria-hidden />} onClick={share} />
        </span>
      </div>
      {sumProblem && (
        <p role="alert" className="text-xs text-danger">
          {sumProblem}
        </p>
      )}
      <ul className="flex w-full flex-col gap-2" aria-label="Variants">
        {variants.map((variant, index) => {
          const canMove = index >= first && variants.length - first > 1
          const name = variant.key || `Variant ${index + 1}`
          return (
            <li
              key={index}
              onDragOver={(event) => {
                if (dragged === null || index < first) return
                event.preventDefault()
              }}
              onDrop={(event) => {
                event.preventDefault()
                if (dragged !== null) move(dragged, index)
                setDragged(null)
              }}
              className={cx(
                'rounded-md border bg-surface',
                problems[index] === undefined ? 'border-line' : 'border-danger',
                dragged === index && 'opacity-50',
              )}
            >
              <div className="relative flex items-center gap-2 px-2 py-1.5">
                {canMove && (
                  // The arrows do the same for the keyboard.
                  <span
                    aria-hidden
                    draggable
                    onDragStart={(event) => {
                      event.dataTransfer.effectAllowed = 'move'
                      event.dataTransfer.setData('text/plain', name)
                      setDragged(index)
                    }}
                    onDragEnd={() => setDragged(null)}
                    className="relative z-1 cursor-grab text-muted"
                  >
                    <GripVertical size={14} />
                  </span>
                )}
                <button
                  type="button"
                  aria-expanded={isOpen(index)}
                  onClick={() => setOpen(states.with(index, !isOpen(index)))}
                  className="flex min-w-0 flex-1 items-center gap-2 rounded-sm text-left after:absolute after:inset-0"
                >
                  <Mark>{letterOf(index)}</Mark>
                  <span className="truncate font-medium">{name}</span>
                  <span className="text-xs text-muted">({Number.isNaN(variant.rollout_percentage) ? '–' : variant.rollout_percentage}%)</span>
                </button>
                {canMove && (
                  <span className="relative z-1 flex">
                    {index > first && (
                      <IconButton size="sm" label={`Move ${name} up`} icon={<ArrowUp size={14} aria-hidden />} onClick={() => move(index, index - 1)} />
                    )}
                    {index < variants.length - 1 && (
                      <IconButton size="sm" label={`Move ${name} down`} icon={<ArrowDown size={14} aria-hidden />} onClick={() => move(index, index + 1)} />
                    )}
                  </span>
                )}
                {isOpen(index) ? (
                  <ChevronDown size={16} aria-hidden className="shrink-0 text-muted" />
                ) : (
                  <ChevronRight size={16} aria-hidden className="shrink-0 text-muted" />
                )}
              </div>
              {isOpen(index) && (
                <div className="flex flex-col gap-3 border-t border-line p-3 pl-9">
                  <Field label={`Variant key ${letterOf(index)}`} error={problems[index]}>
                    <Input
                      mono
                      autoComplete="off"
                      placeholder="Enter a variant key - e.g. control, test, variant_1"
                      value={variant.key}
                      disabled={fixedFirst && index === 0}
                      onValueChange={(key) => replace(index, { key: key.replace(/\s/g, '-') })}
                    />
                  </Field>
                  <Field label="Rollout percentage">
                    <Percentage
                      aria-label={`Rollout percentage of ${name}`}
                      value={variant.rollout_percentage}
                      onChange={(rollout_percentage) => replace(index, { rollout_percentage })}
                    />
                  </Field>
                  <Field label="Description">
                    <TextArea
                      rows={2}
                      placeholder="Enter an optional description for the variant"
                      value={variant.name ?? ''}
                      onChange={(event) => replace(index, { name: event.target.value })}
                    />
                  </Field>
                  {withPayload && (
                    <JsonField
                      label="Payload"
                      hint="Optionally return JSON data when this variant matches."
                      placeholder='{"key": "value"}'
                      value={variant.payload}
                      onChange={(payload) => replace(index, { payload })}
                    />
                  )}
                  {variants.length > 1 && index >= first && (
                    <div className="border-t border-line pt-3">
                      <Button size="sm" variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setRemoving(index)}>
                        Remove variant
                      </Button>
                    </div>
                  )}
                </div>
              )}
            </li>
          )
        })}
      </ul>
      <Button icon={<Plus size={14} aria-hidden />} onClick={add}>
        Add variant
      </Button>
      <ConfirmDialog
        open={target !== undefined}
        onOpenChange={(isAsking) => !isAsking && setRemoving(null)}
        title={`Remove variant “${target?.key || `Variant ${(removing ?? 0) + 1}`}”?`}
        confirmLabel="Remove variant"
        onConfirm={() => {
          if (removing !== null) {
            onChange(variants.toSpliced(removing, 1))
            setOpen(states.toSpliced(removing, 1))
          }
          setRemoving(null)
        }}
      >
        {target && target.payload.trim() !== ''
          ? 'This variant has a payload. Both the variant and its payload are removed when you save.'
          : 'It is removed when you save. The shares of the others stay as they are.'}
      </ConfirmDialog>
    </div>
  )
}
