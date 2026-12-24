import { CircleCheck } from 'lucide-react'
import { type ReactNode, useId } from 'react'
import { Radio } from '@base-ui/react/radio'
import { RadioGroup } from '@base-ui/react/radio-group'

import { cx } from '@/lib/cx'

export interface CardOption<Value extends string> {
  value: Value
  label: string
  description: string
  icon: ReactNode
}

interface CardsProps<Value extends string> {
  label: string
  /** More about the choice, for screen readers and as a line below the label. */
  hint?: string
  options: readonly CardOption<Value>[]
  value: Value
  onChange: (value: Value) => void
}

/** One of a few kinds, as cards side by side. */
export function Cards<Value extends string>({ label, hint, options, value, onChange }: CardsProps<Value>) {
  const id = useId()
  return (
    <div className="flex flex-col gap-1.5">
      <span id={id} className="font-medium">
        {label}
      </span>
      {hint !== undefined && <span className="text-xs text-muted">{hint}</span>}
      <RadioGroup
        aria-labelledby={id}
        value={value}
        onValueChange={(next: unknown) => onChange(next as Value)}
        className="grid grid-cols-[repeat(auto-fit,minmax(10rem,1fr))] gap-3"
      >
        {options.map((option) => (
          <Radio.Root
            key={option.value}
            value={option.value}
            aria-label={option.label}
            className={cx(
              'flex cursor-pointer flex-col gap-1 rounded-md border p-3 text-left',
              option.value === value ? 'border-accent bg-accent-soft outline-1 outline-accent' : 'border-line bg-surface hover:bg-sunken',
            )}
          >
            <span className="flex items-center gap-2 font-medium">
              <span className="text-muted">{option.icon}</span>
              {option.label}
              {option.value === value && <CircleCheck size={16} aria-hidden className="ml-auto text-accent" />}
            </span>
            <span className="text-xs text-muted">{option.description}</span>
          </Radio.Root>
        ))}
      </RadioGroup>
    </div>
  )
}
