import { Checkbox as BaseCheckbox } from '@base-ui/react/checkbox'
import { Field } from '@base-ui/react/field'
import { Switch as BaseSwitch } from '@base-ui/react/switch'
import { Check, Minus } from 'lucide-react'
import { type ReactNode, useRef } from 'react'

import { cx } from '@/lib/cx'

interface ToggleProps {
  label: ReactNode
  hint?: ReactNode
  name?: string
  checked?: boolean
  defaultChecked?: boolean
  onChange?: (checked: boolean) => void
  disabled?: boolean
}

function toggleProps({ checked, defaultChecked, onChange, disabled = false }: ToggleProps) {
  return {
    disabled,
    ...(checked !== undefined && { checked }),
    ...(defaultChecked !== undefined && { defaultChecked }),
    ...(onChange && { onCheckedChange: (next: boolean) => onChange(next) }),
  }
}

function Labelled({ name, label, hint, control }: ToggleProps & { control: ReactNode }) {
  return (
    <Field.Root name={name} className="flex items-start gap-2.5">
      {control}
      <div className="min-w-0">
        <Field.Label className="font-medium">{label}</Field.Label>
        {hint && <Field.Description className="text-xs text-muted">{hint}</Field.Description>}
      </div>
    </Field.Root>
  )
}

/** On or off, for settings that apply at once or with the form. */
export function Switch(props: ToggleProps) {
  return (
    <Labelled
      {...props}
      control={
        <BaseSwitch.Root
          {...toggleProps(props)}
          className="mt-0.5 flex h-4.5 w-8 shrink-0 items-center rounded-full bg-muted p-0.5 transition-colors data-checked:bg-accent data-disabled:opacity-50"
        >
          <BaseSwitch.Thumb className="size-3.5 rounded-full bg-surface transition-transform data-checked:translate-x-3.5" />
        </BaseSwitch.Root>
      }
    />
  )
}

const BOX =
  'flex size-4 shrink-0 items-center justify-center rounded-sm border border-muted bg-surface data-checked:border-accent data-checked:bg-accent data-indeterminate:border-accent data-indeterminate:bg-accent data-disabled:opacity-50'

function Tick() {
  return (
    <BaseCheckbox.Indicator className="text-surface">
      <Check size={12} strokeWidth={3} aria-hidden />
    </BaseCheckbox.Indicator>
  )
}

interface PickBoxProps {
  label: string
  checked: boolean
  /** `withShift` is for a range of rows, from the last one that was pressed. */
  onChange: (checked: boolean, withShift: boolean) => void
  /** Some of many are picked, but not all. */
  some?: boolean
}

/** Picks a row of a list. `label` is for screen readers. In rows that are links, it lies above the link. */
export function PickBox({ label, checked, onChange, some = false }: PickBoxProps) {
  const withShift = useRef(false)
  return (
    <BaseCheckbox.Root
      aria-label={label}
      checked={checked}
      indeterminate={some && !checked}
      // The change itself does not say which keys were held.
      onClickCapture={(event) => {
        withShift.current = event.shiftKey
      }}
      // Shift would also mark the text between two boxes.
      onMouseDown={(event) => {
        if (event.shiftKey) event.preventDefault()
      }}
      onCheckedChange={(next) => onChange(next, withShift.current)}
      className={cx(BOX, 'relative z-1')}
    >
      <BaseCheckbox.Indicator className="text-surface">
        {some && !checked ? <Minus size={12} strokeWidth={3} aria-hidden /> : <Check size={12} strokeWidth={3} aria-hidden />}
      </BaseCheckbox.Indicator>
    </BaseCheckbox.Root>
  )
}

/** For choosing items, or agreeing to something in a form. */
export function Checkbox(props: ToggleProps) {
  return (
    <Labelled
      {...props}
      control={
        <BaseCheckbox.Root {...toggleProps(props)} className={cx(BOX, 'mt-0.5')}>
          <Tick />
        </BaseCheckbox.Root>
      }
    />
  )
}
