import { ChevronsUpDown } from 'lucide-react'
import type { ComponentProps, ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { CONTROL } from '../field'

interface PickerButtonProps extends Omit<ComponentProps<'button'>, 'className'> {
  icon?: ReactNode
  /** While nothing is picked. */
  placeholder: string
  /** Fits its text and does not fill the row. */
  inline?: boolean
}

/** Shows what is picked and opens the picker, in the look of the other boxes with a choice. */
export function PickerButton({ icon, placeholder, inline = false, children, ...props }: PickerButtonProps) {
  const isEmpty = children === null || children === undefined || children === false
  return (
    <button {...props} type="button" role="combobox" aria-expanded={props['aria-expanded'] ?? false} className={cx(CONTROL, 'flex items-center gap-2 text-left', inline ? 'w-auto max-w-full' : 'w-full')}>
      {icon}
      <span className={cx('min-w-0 flex-1 truncate', isEmpty && 'text-muted')}>{isEmpty ? placeholder : children}</span>
      <ChevronsUpDown size={14} className="shrink-0 text-muted" aria-hidden />
    </button>
  )
}
