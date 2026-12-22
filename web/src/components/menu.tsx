import { Menu as Base } from '@base-ui/react/menu'
import { type LinkProps, Link } from '@tanstack/react-router'
import { Check } from 'lucide-react'
import type { ReactElement, ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { POPUP, POPUP_GROUP_LABEL, POPUP_ITEM } from './popup'

interface MenuProps {
  /** The button that opens the menu. */
  trigger: ReactElement
  children: ReactNode
  align?: 'start' | 'end'
  side?: 'top' | 'bottom' | 'right'
}

export function Menu({ trigger, children, align = 'start', side = 'bottom' }: MenuProps) {
  return (
    <Base.Root>
      <Base.Trigger render={trigger} />
      <Base.Portal>
        <Base.Positioner align={align} side={side} sideOffset={4} className="z-50">
          <Base.Popup
            className={cx(POPUP, 'max-h-(--available-height) min-w-48 max-w-80 overflow-y-auto p-1')}
          >
            {children}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}

interface MenuItemProps {
  icon?: ReactNode
  children: ReactNode
  onSelect: () => void
  danger?: boolean
  disabled?: boolean
}

export function MenuItem({ icon, children, onSelect, danger = false, disabled = false }: MenuItemProps) {
  return (
    <Base.Item onClick={onSelect} disabled={disabled} className={cx(POPUP_ITEM, danger && 'text-danger')}>
      {icon}
      {children}
    </Base.Item>
  )
}

/** A menu entry that is a real link, so it can be opened in a new tab. */
export function MenuLink({ link, icon, children }: { link: LinkProps; icon?: ReactNode; children: ReactNode }) {
  return (
    <Base.LinkItem closeOnClick render={<Link {...link} />} className={POPUP_ITEM}>
      {icon}
      {children}
    </Base.LinkItem>
  )
}

interface MenuChoiceProps {
  label: string
  value: string
  options: { value: string; label: ReactNode }[]
  onChange: (value: string) => void
}

/** One choice of several, with a check mark at the current one. */
export function MenuChoice({ label, value, options, onChange }: MenuChoiceProps) {
  return (
    <Base.Group>
      <Base.GroupLabel className={POPUP_GROUP_LABEL}>{label}</Base.GroupLabel>
      <Base.RadioGroup value={value} onValueChange={(next: string) => onChange(next)}>
        {options.map((option) => (
          <Base.RadioItem key={option.value} value={option.value} closeOnClick className={cx(POPUP_ITEM, 'relative pr-8')}>
            <span className="min-w-0 truncate">{option.label}</span>
            <Base.RadioItemIndicator className="absolute right-2 text-accent">
              <Check size={14} aria-hidden />
            </Base.RadioItemIndicator>
          </Base.RadioItem>
        ))}
      </Base.RadioGroup>
    </Base.Group>
  )
}

export function MenuSeparator() {
  return <Base.Separator className="-mx-1 my-1 h-px bg-line" />
}
