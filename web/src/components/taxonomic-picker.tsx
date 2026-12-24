import { Popover as Base } from '@base-ui/react/popover'
import { type ReactElement, type ReactNode, type RefObject, useRef, useState } from 'react'

import { useTeamId } from '@/app/session'

import { POPUP } from './popup'
import type { Accept, TaxonomicGroup, TaxonomicItem } from './taxonomic/groups'
import { TaxonomicPanel } from './taxonomic/panel'

export { type Accept, filterOf, itemOf, type TaxonomicGroup, type TaxonomicItem } from './taxonomic/groups'

interface TaxonomicPickerProps {
  groups: TaxonomicGroup[]
  value?: TaxonomicItem
  onPick: (item: TaxonomicItem) => void
  /** Properties that these events never had are left out, until someone asks for them. */
  eventNames?: string[]
  /** The button that opens it. */
  trigger: ReactElement
  /** What the box to search in says. */
  placeholder?: string
  /** That of the page if missing. */
  teamId?: number
  defaultOpen?: boolean
  onOpenChange?: (open: boolean) => void
  align?: 'start' | 'end'
  /** Leaves out what cannot be used here: a question for each entry, or a list of values. */
  accept?: Accept
}

/**
 * Picks an event, a property, a cohort and so on out of all that the project has. Searches over all groups at once, and knows
 * what was picked lately. `filterOf(item)` makes a condition of what was picked.
 */
export function TaxonomicPicker({ teamId, ...props }: TaxonomicPickerProps) {
  return teamId === undefined ? <PickerOfPage {...props} /> : <Picker {...props} teamId={teamId} />
}

/** Apart, as parts that are shown without a page have no project in their address. */
function PickerOfPage(props: Omit<TaxonomicPickerProps, 'teamId'>) {
  return <Picker {...props} teamId={useTeamId()} />
}

function Picker({ teamId, groups, value, onPick, eventNames, trigger, placeholder, defaultOpen, onOpenChange, align, accept }: TaxonomicPickerProps & { teamId: number }) {
  return (
    <PickerPopover
      trigger={trigger}
      label={placeholder ?? 'Picker'}
      {...(defaultOpen !== undefined && { defaultOpen })}
      {...(onOpenChange && { onOpenChange })}
      {...(align && { align })}
    >
      {(close, input) => (
        <TaxonomicPanel
          teamId={teamId}
          groups={groups}
          value={value}
          placeholder={placeholder}
          inputRef={input}
          {...(eventNames && { eventNames })}
          {...(accept && { accept })}
          onPick={({ item }) => {
            close()
            onPick(item)
          }}
        />
      )}
    </PickerPopover>
  )
}

interface PickerPopoverProps {
  trigger: ReactElement
  label: string
  defaultOpen?: boolean
  onOpenChange?: (open: boolean) => void
  align?: 'start' | 'end'
  children: (close: () => void, input: RefObject<HTMLInputElement | null>) => ReactNode
}

/** The popup of a picker. The card that explains an entry stands outside of it, so nothing is cut off here. */
export function PickerPopover({ trigger, label, defaultOpen = false, onOpenChange, align = 'start', children }: PickerPopoverProps) {
  const [open, setOpen] = useState(defaultOpen)
  const input = useRef<HTMLInputElement>(null)
  const change = (next: boolean) => {
    setOpen(next)
    onOpenChange?.(next)
  }
  return (
    <Base.Root open={open} onOpenChange={(next) => change(next)}>
      <Base.Trigger render={trigger} />
      <Base.Portal>
        <Base.Positioner align={align} sideOffset={4} collisionPadding={8} className="z-50">
          <Base.Popup aria-label={label} initialFocus={input} className={POPUP}>
            {children(() => change(false), input)}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}
