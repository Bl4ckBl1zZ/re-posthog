import { type ReactNode, useId } from 'react'

import { Button } from '@/components/button'
import { cx } from '@/lib/cx'

import { isJson } from './model'

/** Parts of JSON with a colour. Everything between them stays as it is. */
const TOKENS = /("(?:\\.|[^"\\])*"?)(\s*:)?|\b(true|false|null)\b|-?\b\d+(?:\.\d+)?(?:[eE][+-]?\d+)?\b/g

function colour(text: string): ReactNode[] {
  const parts: ReactNode[] = []
  let end = 0
  for (const match of text.matchAll(TOKENS)) {
    const [all, quoted, colon, word] = match
    if (match.index > end) parts.push(text.slice(end, match.index))
    const look = quoted === undefined ? (word === undefined ? 'text-warning' : 'text-danger') : colon === undefined ? 'text-success' : 'text-accent'
    parts.push(
      <span key={match.index} className={look}>
        {quoted ?? all}
      </span>,
      colon ?? '',
    )
    end = match.index + all.length
  }
  parts.push(text.slice(end))
  return parts
}

/** Where the browser stopped to understand the text, in words. */
export function jsonProblem(text: string): string | undefined {
  if (text.trim() === '' || isJson(text)) return undefined
  return /^\s*[["{\d-]/.test(text) ? 'This JSON is not finished, or has a mistake.' : 'This is not JSON. Text needs quotes: "like this".'
}

/** Same letters, breaks and gaps in both layers, or the colours stand next to the text. */
const LAYER = 'col-start-1 row-start-1 min-h-16 px-2.5 py-1.5 font-mono text-xs leading-5 whitespace-pre-wrap wrap-anywhere'

interface JsonFieldProps {
  label: ReactNode
  hint?: ReactNode
  value: string
  onChange: (value: string) => void
  placeholder?: string
  /** An error of the page. That of the text itself is shown without it. */
  error?: string | undefined
  readOnly?: boolean
  hideLabel?: boolean
}

/** A box for JSON with colours, that says while typing when it is none. Grows with its text. */
export function JsonField({ label, hint, value, onChange, placeholder, error, readOnly = false, hideLabel = false }: JsonFieldProps) {
  const id = useId()
  const problem = error ?? jsonProblem(value)
  const canFormat = !readOnly && value.trim() !== '' && isJson(value) && JSON.stringify(JSON.parse(value), null, 2) !== value
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <div className="flex items-center justify-between gap-2">
        <label htmlFor={id} className={cx('font-medium', hideLabel && 'sr-only')}>
          {label}
        </label>
        {canFormat && (
          <Button size="sm" variant="ghost" onClick={() => onChange(JSON.stringify(JSON.parse(value), null, 2))}>
            Format
          </Button>
        )}
      </div>
      <div
        className={cx(
          'grid rounded-md border bg-surface focus-within:border-accent',
          problem === undefined ? 'border-control' : 'border-danger',
          readOnly && 'bg-sunken',
        )}
      >
        <pre aria-hidden className={cx(LAYER, 'pointer-events-none')}>
          {colour(value)}
          {/* A last empty line would have no height. */}
          {'\n'}
        </pre>
        <textarea
          id={id}
          value={value}
          readOnly={readOnly}
          placeholder={placeholder}
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          aria-invalid={problem !== undefined}
          aria-describedby={`${id}-hint`}
          onChange={(event) => onChange(event.target.value)}
          className={cx(LAYER, 'resize-none overflow-hidden bg-transparent text-transparent caret-text outline-none placeholder:text-muted')}
        />
      </div>
      <p id={`${id}-hint`} className={cx('text-xs', problem === undefined ? 'text-muted' : 'text-danger')} aria-live="polite">
        {problem ?? hint}
      </p>
    </div>
  )
}
