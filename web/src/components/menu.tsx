import { Menu as Base } from '@base-ui/react/menu'
import { type LinkProps, Link } from '@tanstack/react-router'
import { Check, ChevronRight } from 'lucide-react'
import { Fragment, isValidElement, type ReactElement, type ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { AppLink } from './app-link'
import { Kbd } from './page'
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
  /** Turns the entry off, and says why below its name. */
  disabledReason?: string | undefined
  /** Keys that do the same, as they stand on the keyboard. */
  hint?: ReactNode
}

export function MenuItem({ icon, children, onSelect, danger = false, disabled = false, disabledReason, hint }: MenuItemProps) {
  const isOff = disabledReason !== undefined
  return (
    <Base.Item onClick={onSelect} disabled={disabled || isOff} className={cx(POPUP_ITEM, danger && 'text-danger')}>
      {icon}
      {isOff ? (
        <span className="flex min-w-0 flex-col">
          <span>{children}</span>
          <span className="text-xs text-muted">{disabledReason}</span>
        </span>
      ) : (
        children
      )}
      {hint !== undefined && <span className="ml-auto pl-3 text-xs text-muted">{hint}</span>}
    </Base.Item>
  )
}

/** The same entry as data, for `rowMenu` of a table and for `MenuItems`. Either does something or leads somewhere. */
export interface MenuItem {
  label: ReactNode
  icon?: ReactNode
  onSelect?: (() => void) | undefined
  /** The same as `onSelect`. */
  onClick?: (() => void) | undefined
  /** A page of the app, with a checked address. */
  link?: LinkProps
  /** An address as text. */
  href?: string
  danger?: boolean
  disabled?: boolean
  disabledReason?: string | undefined
  /** Such as `['Ctrl', 'D']`. */
  keys?: readonly string[]
  /** A line above it. */
  separator?: boolean
  /** More entries, in a menu beside it. */
  items?: readonly MenuEntry[]
}
/** An entry as data or as an element. What is not there is left out, so conditions can stand in the list. */
export type MenuEntry = MenuItem | ReactElement | null | undefined | false

/** Entries that are written as data, inside of `Menu`. */
export function MenuItems({ items }: { items: readonly MenuEntry[] }) {
  return items.map((item, index) => {
    if (!item) return null
    if (isValidElement(item)) return <Fragment key={index}>{item}</Fragment>
    const entry = item
    return (
      <Fragment key={index}>
        {entry.separator && index > 0 && <MenuSeparator />}
        <Entry {...entry} />
      </Fragment>
    )
  })
}

function Entry({ label, icon, onSelect, onClick, link, href, danger = false, disabled = false, disabledReason, keys, items }: MenuItem) {
  if (items) {
    return (
      <MenuMore label={label} icon={icon}>
        <MenuItems items={items} />
      </MenuMore>
    )
  }
  if (!disabled && disabledReason === undefined) {
    if (link) {
      return (
        <MenuLink link={link} icon={icon}>
          {label}
        </MenuLink>
      )
    }
    if (href !== undefined) {
      return (
        <Base.LinkItem closeOnClick render={<AppLink href={href} />} className={POPUP_ITEM}>
          {icon}
          {label}
        </Base.LinkItem>
      )
    }
  }
  return (
    <MenuItem
      icon={icon}
      danger={danger}
      disabled={disabled}
      disabledReason={disabledReason}
      onSelect={() => {
        onSelect?.()
        onClick?.()
      }}
      {...(keys && { hint: keys.map((key) => <Kbd key={key}>{key}</Kbd>) })}
    >
      {label}
    </MenuItem>
  )
}

/** An entry that opens more of them beside it. */
export function MenuMore({ label, icon, children }: { label: ReactNode; icon?: ReactNode; children: ReactNode }) {
  return (
    <Base.SubmenuRoot>
      <Base.SubmenuTrigger className={cx(POPUP_ITEM, 'data-popup-open:bg-sunken')}>
        {icon}
        {label}
        <ChevronRight size={14} className="ml-auto text-muted" aria-hidden />
      </Base.SubmenuTrigger>
      <Base.Portal>
        <Base.Positioner sideOffset={2} alignOffset={-4} className="z-50">
          <Base.Popup className={cx(POPUP, 'max-h-(--available-height) min-w-48 max-w-80 overflow-y-auto p-1')}>{children}</Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.SubmenuRoot>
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

/** An entry that leads out of the app, in a new tab. */
export function MenuAnchor({ href, children }: { href: string; children: ReactNode }) {
  return (
    <Base.LinkItem closeOnClick href={href} target="_blank" rel="noopener noreferrer" className={cx(POPUP_ITEM, 'text-xs text-muted')}>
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
