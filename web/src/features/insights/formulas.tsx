import { Plus, X } from 'lucide-react'
import { type KeyboardEvent, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { seriesLetter } from '@/components/series/series'
import { Switch } from '@/components/switch'

import type { EditorProps } from './parts'
import { type FormulaNode, formulasOf, without, withFormulas } from './query'

/** Letters in capitals, and only what a formula can have. */
export const cleanFormula = (text: string): string => text.toUpperCase().replace(/[^A-Z0-9 \-*^+/().]/g, '')

/** "Formula mode": what is calculated from the series, in place of them. */
export function Formulas({ query, onChange }: EditorProps) {
  const filter = query.trendsFilter ?? {}
  const formulas = formulasOf(filter)
  const change = (next: FormulaNode[]) => onChange({ ...query, trendsFilter: withFormulas(filter, next) })
  const letters = (query.series ?? []).map((_, index) => seriesLetter(index))
  return (
    <>
      <Switch
        label="Formula mode"
        hint="Calculates new results from the series, such as A / B."
        checked={formulas.length > 0}
        onChange={(on) => change(on ? [{ formula: '' }] : [])}
      />
      {formulas.map((node, index) => (
        <FormulaRow
          // A formula from elsewhere, such as the source, begins with fresh fields.
          key={`${index} ${node.formula} ${node.custom_name ?? ''}`}
          index={index}
          node={node}
          example={letters.length > 1 ? `${letters[0]} / ${letters[1]} * 100` : 'A * 100'}
          onChange={(next) => change(formulas.with(index, next))}
          onRemove={() => change(formulas.toSpliced(index, 1))}
          isLast={formulas.length === 1}
        />
      ))}
      {formulas.length > 0 && (
        <div>
          <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => change([...formulas, { formula: '' }])}>
            Add formula
          </Button>
        </div>
      )}
    </>
  )
}

interface FormulaRowProps {
  index: number
  node: FormulaNode
  example: string
  onChange: (node: FormulaNode) => void
  onRemove: () => void
  isLast: boolean
}

/** Counts once somebody leaves the field or presses Enter, so that no half formula runs. */
function FormulaRow({ index, node, example, onChange, onRemove, isLast }: FormulaRowProps) {
  const [formula, setFormula] = useState(node.formula)
  const [name, setName] = useState(node.custom_name ?? '')
  const keep = () => {
    const next = without({ ...node, formula, custom_name: name.trim() || undefined })
    if (formula !== node.formula || (name.trim() || undefined) !== node.custom_name) onChange(next)
  }
  const onEnter = (event: KeyboardEvent) => {
    if (event.key === 'Enter') keep()
  }
  return (
    <div className="flex items-center gap-2">
      <Input mono aria-label={`Formula ${index + 1}`} placeholder={`Example: ${example}`} value={formula} onValueChange={(text) => setFormula(cleanFormula(text))} onBlur={keep} onKeyDown={onEnter} />
      <Input aria-label={`Name of formula ${index + 1}`} placeholder="Name" value={name} onValueChange={setName} onBlur={keep} onKeyDown={onEnter} />
      <IconButton label={isLast ? 'Remove formula and leave formula mode' : `Remove formula ${index + 1}`} icon={<X size={14} aria-hidden />} onClick={onRemove} />
    </div>
  )
}
