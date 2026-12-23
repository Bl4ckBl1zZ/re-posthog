import { Field } from '@base-ui/react/field'
import { Radio } from '@base-ui/react/radio'
import { RadioGroup as Base } from '@base-ui/react/radio-group'
import { type ReactNode, useId } from 'react'

export interface RadioOption<T extends string> {
  value: T
  label: string
  hint?: ReactNode
}

interface RadioGroupProps<T extends string> {
  label: ReactNode
  /** Key in the submitted values, and in the `attr` of a server error. */
  name: string
  options: readonly RadioOption<T>[]
  value?: T
  onChange?: (value: T) => void
  /** Without it and without a value, nothing is chosen, and people can leave it like that. */
  required?: boolean
}

/** A question with a few answers that are all visible. Use it where people should think before they answer. */
export function RadioGroup<T extends string>({ label, name, options, value, onChange, required = false }: RadioGroupProps<T>) {
  const id = useId()
  return (
    <Field.Root name={name} className="flex min-w-0 flex-col gap-2">
      <span id={id} className="font-medium">
        {label}
      </span>
      <Base
        aria-labelledby={id}
        required={required}
        {...(value !== undefined && { value })}
        {...(onChange && { onValueChange: (next: unknown) => onChange(next as T) })}
        className="flex flex-col gap-2"
      >
        {options.map((option) => (
          <Field.Item key={option.value} className="flex items-start gap-2.5">
            <Radio.Root
              value={option.value}
              className="mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full border border-muted bg-surface data-checked:border-accent"
            >
              <Radio.Indicator className="size-2 rounded-full bg-accent" />
            </Radio.Root>
            <div className="min-w-0">
              <Field.Label>{option.label}</Field.Label>
              {option.hint && <Field.Description className="text-xs text-muted">{option.hint}</Field.Description>}
            </div>
          </Field.Item>
        ))}
      </Base>
      <Field.Error className="text-xs text-danger" />
    </Field.Root>
  )
}
