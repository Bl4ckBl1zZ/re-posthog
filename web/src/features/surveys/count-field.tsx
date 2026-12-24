import { TextField } from '@/components/field'

/** An empty box is no number. */
const toCount = (text: string) => (/^\d{1,9}$/.test(text) ? Number(text) : null)

interface CountProps {
  label: string
  hint?: string
  hideLabel?: boolean
  value: number | null | undefined
  onChange: (value: number | null) => void
}

export function CountField({ label, hint, hideLabel, value, onChange }: CountProps) {
  return (
    <TextField
      label={label}
      {...(hint !== undefined && { hint })}
      {...(hideLabel !== undefined && { hideLabel })}
      inputMode="numeric"
      value={value === null || value === undefined ? '' : String(value)}
      onValueChange={(text) => onChange(toCount(text))}
    />
  )
}
