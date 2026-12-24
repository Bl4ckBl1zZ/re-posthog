import { Pencil, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Input, TextField } from '@/components/field'

import { fitsAny, isBadPattern } from './settings'

interface PatternListProps {
  /** What they are, such as "Pages that start a recording". */
  label: string
  hint?: string
  patterns: readonly string[]
  onChange: (patterns: string[]) => void
  placeholder?: string
  /** False for plain addresses. */
  isRegex?: boolean
  disabled?: boolean
}

/** Addresses that are added, changed and removed one by one, with a box to try them. */
export function PatternList({ label, hint, patterns, onChange, placeholder = 'Such as ^https://example\\.com/checkout', isRegex = true, disabled = false }: PatternListProps) {
  /** The number of the one that is edited, or a new one. */
  const [editing, setEditing] = useState<number | 'new' | null>(null)
  const [tried, setTried] = useState('')
  const box = (index: number | 'new') => (
    <PatternBox
      before={index === 'new' ? '' : (patterns[index] ?? '')}
      others={patterns.filter((_, other) => other !== index)}
      isRegex={isRegex}
      placeholder={placeholder}
      onCancel={() => setEditing(null)}
      onSave={(pattern) => {
        onChange(index === 'new' ? [...patterns, pattern] : patterns.with(index, pattern))
        setEditing(null)
      }}
    />
  )
  return (
    <section aria-label={label} className="flex flex-col gap-2">
      <div className="flex flex-wrap items-start gap-2">
        <div className="min-w-0 flex-1">
          <h4 className="font-medium">{label}</h4>
          {hint && <p className="text-xs text-muted">{hint}</p>}
        </div>
        {!disabled && (
          <Button size="sm" icon={<Plus size={14} aria-hidden />} aria-label={`Add to: ${label}`} onClick={() => setEditing('new')}>
            Add
          </Button>
        )}
      </div>
      {editing === 'new' && box('new')}
      {patterns.length > 0 && (
        <ul className="flex flex-col gap-1">
          {patterns.map((pattern, index) =>
            editing === index ? (
              <li key={index}>{box(index)}</li>
            ) : (
              <li key={index} className="flex items-center rounded-md border border-line pl-2">
                <span className="min-w-0 flex-1 truncate font-mono text-xs" title={pattern}>
                  {pattern}
                </span>
                {!disabled && (
                  <>
                    <IconButton size="sm" label={`Edit ${pattern}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(index)} />
                    <IconButton
                      size="sm"
                      label={`Remove ${pattern}`}
                      icon={<X size={14} aria-hidden />}
                      onClick={() => {
                        setEditing(null)
                        onChange(patterns.filter((_, other) => other !== index))
                      }}
                    />
                  </>
                )}
              </li>
            ),
          )}
        </ul>
      )}
      {isRegex && patterns.length > 0 && !disabled && (
        <div className="flex flex-col gap-1">
          <TextField label="Try an address" type="url" placeholder="https://example.com/checkout?step=2" value={tried} onValueChange={setTried} />
          {tried.trim() !== '' && (
            <p role="status" className={fitsAny(patterns, tried.trim()) ? 'text-xs text-success' : 'text-xs text-danger'}>
              {fitsAny(patterns, tried.trim()) ? 'At least one of them fits.' : 'None of them fits.'}
            </p>
          )}
        </div>
      )}
    </section>
  )
}

interface PatternBoxProps {
  before: string
  others: readonly string[]
  isRegex: boolean
  placeholder: string
  onSave: (pattern: string) => void
  onCancel: () => void
}

/** Not a form of its own, as it can stand in one. */
function PatternBox({ before, others, isRegex, placeholder, onSave, onCancel }: PatternBoxProps) {
  const [text, setText] = useState(before)
  const pattern = text.trim()
  const problem =
    pattern === '' ? undefined : isRegex && isBadPattern(pattern) ? 'This is not a regular expression' : others.includes(pattern) ? 'It is in the list already' : undefined
  const save = () => {
    if (pattern !== '' && problem === undefined) onSave(pattern)
  }
  return (
    <div className="flex flex-col gap-1 rounded-md border border-line bg-sunken p-2">
      <div className="flex flex-wrap gap-2">
        <div className="min-w-48 flex-1">
          <Input
            mono
            autoFocus
            aria-label={isRegex ? 'Regular expression for the address' : 'Address'}
            aria-invalid={problem !== undefined}
            autoComplete="off"
            placeholder={placeholder}
            value={text}
            onValueChange={setText}
            onKeyDown={(event) => {
              if (event.key === 'Enter') {
                event.preventDefault()
                save()
              } else if (event.key === 'Escape') {
                event.stopPropagation()
                onCancel()
              }
            }}
          />
        </div>
        <Button onClick={onCancel}>Cancel</Button>
        <Button disabled={pattern === '' || problem !== undefined} onClick={save}>
          Save
        </Button>
      </div>
      {problem !== undefined && (
        <p role="alert" className="text-xs text-danger">
          {problem}
        </p>
      )}
    </div>
  )
}
