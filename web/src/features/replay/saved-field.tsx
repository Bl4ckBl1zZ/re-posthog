import { type KeyboardEvent, type ReactNode, useState } from 'react'

import { TextField } from '@/components/field'

interface SavedFieldProps {
  label: ReactNode
  hint?: ReactNode
  value: string
  onSave: (value: string) => void
  /** Why this cannot be saved. */
  problem?: (value: string) => string | undefined
  type?: 'text' | 'number'
  min?: number
  max?: number
  step?: number | 'any'
  mono?: boolean
  placeholder?: string
  disabled?: boolean
}

/** Saves when somebody presses Enter or goes on. Escape brings back what was there. */
export function SavedField({ value, onSave, problem, ...props }: SavedFieldProps) {
  const [typed, setTyped] = useState<string | null>(null)
  const error = typed === null ? undefined : problem?.(typed)
  const save = () => {
    if (typed === null || error !== undefined) return
    setTyped(null)
    if (typed.trim() !== value) onSave(typed.trim())
  }
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'Escape') setTyped(null)
    else if (event.key === 'Enter') {
      event.preventDefault()
      save()
    }
  }
  return <TextField {...props} autoComplete="off" error={error} value={typed ?? value} onValueChange={setTyped} onBlur={save} onKeyDown={onKeyDown} />
}

/** For `problem` of a number. An empty box is no number. */
export const between = (min: number, max: number) => (value: string) => {
  const number = Number(value)
  return value.trim() === '' || Number.isNaN(number) || number < min || number > max ? `Enter a number from ${min} to ${max}` : undefined
}
