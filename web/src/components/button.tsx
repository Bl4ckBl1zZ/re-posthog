import { Button as BaseButton } from '@base-ui/react/button'
import { createLink } from '@tanstack/react-router'
import { LoaderCircle, X } from 'lucide-react'
import type { ComponentProps, ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { Tooltip } from './tooltip'

export type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger'
export type ButtonSize = 'sm' | 'md'

const VARIANTS: Record<ButtonVariant, string> = {
  primary: 'bg-solid text-on-solid not-disabled:hover:bg-solid-hover',
  secondary: 'border border-control bg-surface not-disabled:hover:bg-sunken',
  ghost: 'text-muted not-disabled:hover:bg-sunken not-disabled:hover:text-text data-popup-open:bg-sunken',
  danger: 'border border-danger bg-surface text-danger not-disabled:hover:bg-danger-soft',
}

function buttonClass(variant: ButtonVariant, size: ButtonSize, square = false) {
  return cx(
    'inline-flex shrink-0 items-center justify-center gap-1.5 rounded-md font-medium whitespace-nowrap transition-colors select-none disabled:opacity-50 aria-disabled:opacity-50',
    size === 'sm' ? 'h-6.5 text-xs' : 'h-8 text-sm',
    square ? (size === 'sm' ? 'w-6.5' : 'w-8') : size === 'sm' ? 'px-2' : 'px-3',
    VARIANTS[variant],
  )
}

interface ButtonProps extends Omit<ComponentProps<'button'>, 'className'> {
  variant?: ButtonVariant
  size?: ButtonSize
  icon?: ReactNode
  /** Shows a spinner and blocks clicks. Focus stays on the button. */
  loading?: boolean
  /** Turns the button off and says why, to the mouse, the keyboard and screen readers. */
  disabledReason?: string | undefined
}

export function Button(all: ButtonProps) {
  const { variant = 'secondary', size = 'md', icon, loading = false, disabled = false, disabledReason, type = 'button', children, ...props } = all
  const isOff = disabledReason !== undefined
  const button = (
    <BaseButton
      {...props}
      type={type}
      disabled={disabled || loading || isOff}
      focusableWhenDisabled={loading || isOff}
      aria-busy={loading || undefined}
      className={buttonClass(variant, size)}
    >
      {loading ? <LoaderCircle size={14} className="animate-spin" aria-hidden /> : icon}
      {children}
    </BaseButton>
  )
  // The same element while the reason comes and goes. A new one would lose the focus, and a click that has begun.
  return 'disabledReason' in all ? <Tooltip content={disabledReason}>{button}</Tooltip> : button
}

interface IconButtonProps extends Omit<ButtonProps, 'icon' | 'children'> {
  /** Name for screen readers, also shown as a tooltip. */
  label: string
  icon: ReactNode
}

export function IconButton({
  label,
  icon,
  variant = 'ghost',
  size = 'md',
  loading = false,
  disabled = false,
  disabledReason,
  type = 'button',
  ...props
}: IconButtonProps) {
  const isOff = disabledReason !== undefined
  return (
    <Tooltip content={isOff ? `${label}: ${disabledReason}` : label}>
      <BaseButton
        {...props}
        type={type}
        disabled={disabled || loading || isOff}
        focusableWhenDisabled={isOff}
        aria-label={label}
        className={buttonClass(variant, size, true)}
      >
        {loading ? <LoaderCircle size={14} className="animate-spin" aria-hidden /> : icon}
      </BaseButton>
    </Tooltip>
  )
}

/**
 * Closes a dialog. It has the focus when the dialog opens, so it has no tooltip: that would open with the dialog, and the
 * first Escape would close only the tooltip.
 */
export function CloseButton({ label = 'Close', size = 'md', ...props }: Omit<ComponentProps<'button'>, 'className' | 'children'> & { label?: string; size?: ButtonSize }) {
  return (
    <BaseButton {...props} aria-label={label} className={buttonClass('ghost', size, true)}>
      <X size={16} aria-hidden />
    </BaseButton>
  )
}

interface AnchorProps extends Omit<ComponentProps<'a'>, 'className'> {
  variant?: ButtonVariant
  size?: ButtonSize
  icon?: ReactNode
}

/** For addresses outside the app. Pages of the app have `LinkButton`. */
export function ButtonAnchor({ variant = 'secondary', size = 'md', icon, children, ...props }: AnchorProps) {
  return (
    <a {...props} className={buttonClass(variant, size)}>
      {icon}
      {children}
    </a>
  )
}

/** A link that looks like a button. Takes the typed props of the router's `Link`. */
export const LinkButton = createLink(ButtonAnchor)
