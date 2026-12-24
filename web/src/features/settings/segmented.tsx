import { Radio } from '@base-ui/react/radio'
import { RadioGroup } from '@base-ui/react/radio-group'

import { cx } from '@/lib/cx'

interface SegmentedProps<T extends string> {
  label: string
  options: readonly { value: T; label: string }[]
  /** Null while the answers behind it differ. */
  value: T | null
  onChange: (value: T) => void
  disabled?: readonly T[]
}

/** A few short answers beside each other. The arrow keys go through them. */
export function Segmented<T extends string>({ label, options, value, onChange, disabled = [] }: SegmentedProps<T>) {
  return (
    <RadioGroup
      aria-label={label}
      value={value}
      onValueChange={(next: unknown) => onChange(next as T)}
      className="flex w-fit shrink-0 rounded-md border border-control bg-surface p-0.5"
    >
      {options.map((option) => (
        <Radio.Root
          key={option.value}
          value={option.value}
          disabled={disabled.includes(option.value)}
          className={cx(
            'flex h-6 cursor-default items-center rounded-sm px-2 text-xs font-medium whitespace-nowrap text-muted',
            'hover:text-text data-checked:bg-solid data-checked:text-on-solid data-disabled:opacity-40',
          )}
        >
          {option.label}
        </Radio.Root>
      ))}
    </RadioGroup>
  )
}
