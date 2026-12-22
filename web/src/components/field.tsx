import { Field as BaseField } from '@base-ui/react/field'
import { Input as BaseInput } from '@base-ui/react/input'
import type { ComponentProps, ReactNode } from 'react'

import { cx } from '@/lib/cx'

/** Look of every control that holds a value. iOS zooms in below 16 px, hence `coarse`. */
export const CONTROL =
  'h-8 w-full min-w-0 rounded-md border border-control bg-surface px-2.5 text-sm transition-colors hover:border-muted focus-visible:border-accent focus-visible:outline-1 focus-visible:outline-offset-0 disabled:bg-sunken disabled:text-muted data-invalid:border-danger pointer-coarse:text-[1rem]'

interface FieldProps {
  label: ReactNode
  /** Key in the submitted values, and in the `attr` of a server error. */
  name?: string
  hint?: ReactNode
  /** Keeps the label for screen readers only. */
  hideLabel?: boolean
  /** An error known by the page. Browser and server errors are shown without it. */
  error?: string | undefined
  children: ReactNode
}

/** Label, hint and errors around one control. */
export function Field({ label, name, hint, hideLabel = false, error, children }: FieldProps) {
  return (
    <BaseField.Root name={name} invalid={error === undefined ? undefined : true} className="flex min-w-0 flex-col gap-1">
      <BaseField.Label className={cx('font-medium', hideLabel && 'sr-only')}>{label}</BaseField.Label>
      {children}
      {hint && <BaseField.Description className="text-xs text-muted">{hint}</BaseField.Description>}
      {error === undefined ? (
        <BaseField.Error className="text-xs text-danger" />
      ) : (
        <BaseField.Error match className="text-xs text-danger">
          {error}
        </BaseField.Error>
      )}
    </BaseField.Root>
  )
}

export interface InputProps extends Omit<ComponentProps<'input'>, 'className' | 'onChange' | 'defaultValue' | 'value'> {
  value?: string
  defaultValue?: string
  onValueChange?: (value: string) => void
  mono?: boolean
}

export function Input({ mono = false, ...props }: InputProps) {
  return <BaseInput {...props} className={cx(CONTROL, mono && 'font-mono')} />
}

type TextFieldProps = InputProps & Omit<FieldProps, 'children'>

/** The usual case: a labelled text input. */
export function TextField({ label, name, hint, hideLabel, error, ...props }: TextFieldProps) {
  return (
    <Field
      label={label}
      hint={hint}
      error={error}
      {...(name !== undefined && { name })}
      {...(hideLabel !== undefined && { hideLabel })}
    >
      <Input {...props} />
    </Field>
  )
}

interface TextAreaProps extends Omit<ComponentProps<'textarea'>, 'className'> {
  mono?: boolean
}

export function TextArea({ mono = false, rows = 4, ...props }: TextAreaProps) {
  return (
    <BaseField.Control
      render={<textarea {...props} rows={rows} />}
      className={cx(CONTROL, 'h-auto resize-y py-1.5', mono && 'font-mono')}
    />
  )
}
