import { Select as Base } from '@base-ui/react/select'
import { Check, ChevronsUpDown } from 'lucide-react'
import type { ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { CONTROL } from './field'
import { POPUP, POPUP_ITEM } from './popup'

export interface SelectOption<T extends string> {
  value: T
  label: string
  description?: string
  disabled?: boolean
}

interface SelectProps<T extends string> {
  options: readonly SelectOption<T>[]
  value?: T
  defaultValue?: T
  onChange?: (value: T) => void
  /** Needed where no `Field` gives a label. */
  'aria-label'?: string
  placeholder?: string
  disabled?: boolean
  /** Fits its text and does not fill the row. */
  inline?: boolean
}

/** One of a few fixed options. Use `Combobox` for more than about 12. */
export function Select<T extends string>({
  options,
  value,
  defaultValue,
  onChange,
  placeholder,
  disabled = false,
  inline = false,
  'aria-label': ariaLabel,
}: SelectProps<T>) {
  return (
    <Base.Root<T>
      items={options}
      {...(value !== undefined && { value })}
      {...(defaultValue !== undefined && { defaultValue })}
      onValueChange={(next) => {
        if (next !== null) onChange?.(next)
      }}
      disabled={disabled}
    >
      <Base.Trigger
        aria-label={ariaLabel}
        // Beside another control in a `Field`, both would have the name of the field.
        {...(ariaLabel !== undefined && { 'aria-labelledby': undefined })}
        className={cx(CONTROL, 'flex items-center justify-between gap-2 text-left', inline ? 'w-auto shrink-0' : 'w-full')}
      >
        <Base.Value placeholder={placeholder} className="truncate data-placeholder:text-muted" />
        <Base.Icon className="shrink-0 text-muted">
          <ChevronsUpDown size={14} aria-hidden />
        </Base.Icon>
      </Base.Trigger>
      <Base.Portal>
        <Base.Positioner alignItemWithTrigger={false} sideOffset={4} className="z-50">
          <Base.Popup
            className={cx(POPUP, 'max-h-[min(24rem,var(--available-height))] min-w-(--anchor-width) overflow-y-auto p-1')}
          >
            <Base.List>
              {options.map((option) => (
                <Base.Item
                  key={option.value}
                  value={option.value}
                  disabled={option.disabled ?? false}
                  className={cx(POPUP_ITEM, 'pr-8', 'relative')}
                >
                  <span className="flex flex-col">
                    <Base.ItemText>{option.label}</Base.ItemText>
                    {option.description && <Hint>{option.description}</Hint>}
                  </span>
                  <Base.ItemIndicator className="absolute right-2 text-accent">
                    <Check size={14} aria-hidden />
                  </Base.ItemIndicator>
                </Base.Item>
              ))}
            </Base.List>
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}

function Hint({ children }: { children: ReactNode }) {
  return <span className="max-w-72 text-xs text-muted">{children}</span>
}
