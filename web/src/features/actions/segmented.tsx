import { Radio } from '@base-ui/react/radio'
import { RadioGroup } from '@base-ui/react/radio-group'

import { cx } from '@/lib/cx'

interface SegmentedProps<T extends string> {
  /** Name for screen readers. */
  label: string
  options: readonly { value: T; label: string }[]
  value: T
  onChange: (value: T) => void
  size?: 'sm' | 'md'
  /** All parts together fill the row. */
  wide?: boolean
}

/** One of a few, all in sight beside each other. */
export function Segmented<T extends string>({ label, options, value, onChange, size = 'md', wide = false }: SegmentedProps<T>) {
  return (
    <RadioGroup
      aria-label={label}
      value={value}
      onValueChange={(next: unknown) => onChange(next as T)}
      className={cx('flex min-w-0 overflow-x-auto rounded-md border border-control bg-surface p-0.5', wide ? 'w-full' : 'w-fit')}
    >
      {options.map((option) => (
        <Radio.Root
          key={option.value}
          value={option.value}
          className={cx(
            'flex shrink-0 cursor-pointer items-center justify-center rounded-sm font-medium whitespace-nowrap text-muted select-none hover:text-text data-checked:bg-solid data-checked:text-on-solid',
            size === 'sm' ? 'h-5.5 px-1.5 text-xs' : 'h-6.5 px-2.5 text-sm',
            wide && 'flex-1',
          )}
        >
          {option.label}
        </Radio.Root>
      ))}
    </RadioGroup>
  )
}
