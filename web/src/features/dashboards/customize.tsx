import { Keyboard, Settings2 } from 'lucide-react'

import { Button, IconButton } from '@/components/button'
import { Kbd } from '@/components/page'
import { Popover } from '@/components/popover'
import { RadioGroup } from '@/components/radio-group'
import { showKeys } from '@/lib/shortcuts'

import type { Compaction, Customization, DashboardChange, Spacing } from './api'
import { showsTabs } from './groups'
import { compactionOf, spacingOf } from './layout'

const SPACING_NAMES: Record<Spacing, string> = { tight: 'Tight', condensed: 'Compact', standard: 'Standard', relaxed: 'Relaxed', wide: 'Wide' }
/** Others stay in the list of a dashboard that has them. */
const USUAL_SPACINGS: Spacing[] = ['tight', 'condensed', 'standard']

const COMPACTIONS: { value: Compaction; label: string; hint: string }[] = [
  { value: 'vertical', label: 'Stack tiles upward', hint: 'Recommended. The others close the gap.' },
  { value: 'stable', label: 'Free-form placement', hint: 'Tiles stay where you put them, with gaps between them.' },
  { value: 'horizontal', label: 'Stack tiles to the left', hint: 'The others close the gap from the right.' },
]

interface CustomizeMenuProps {
  customization: Customization | undefined
  hasGroups: boolean
  onChange: (change: Pick<DashboardChange, 'grid_spacing' | 'layout_compaction' | 'group_display'>) => void
}

/** How the tiles of a dashboard stand. Every choice is saved at once. */
export function CustomizeMenu({ customization, hasGroups, onChange }: CustomizeMenuProps) {
  const spacing = spacingOf(customization)
  const compaction = compactionOf(customization)
  return (
    <Popover
      label="Customize dashboard"
      align="end"
      trigger={<Button icon={<Settings2 size={14} aria-hidden />}>Customize</Button>}
    >
      <div className="flex w-[min(20rem,calc(100vw-2rem))] flex-col gap-4 p-3">
        <RadioGroup
          label="Tile density"
          name="spacing"
          value={spacing}
          options={[...USUAL_SPACINGS, ...(USUAL_SPACINGS.includes(spacing) ? [] : [spacing])].map((value) => ({ value, label: SPACING_NAMES[value] }))}
          onChange={(grid_spacing) => onChange({ grid_spacing })}
        />
        <RadioGroup
          label="When you move a tile"
          name="compaction"
          value={compaction}
          options={COMPACTIONS.filter(({ value }) => value !== 'horizontal' || compaction === 'horizontal')}
          onChange={(layout_compaction) => onChange({ layout_compaction })}
        />
        {hasGroups && (
          <RadioGroup
            label="Show groups as"
            name="groups"
            value={showsTabs(customization) ? 'tabs' : 'sections'}
            options={[
              { value: 'sections', label: 'Sections' },
              { value: 'tabs', label: 'Tabs' },
            ]}
            onChange={(group_display) => onChange({ group_display })}
          />
        )}
      </div>
    </Popover>
  )
}

/** The keys of a dashboard. The page listens to them, and the window below lists them. */
export const KEYS = {
  refresh: 'mod+alt+r',
  dates: 'mod+alt+d',
  filters: 'mod+alt+f',
  insight: 'mod+alt+n',
  text: 'mod+alt+a',
  undo: 'mod+z',
  redo: 'mod+shift+z',
} as const

const KEY_NAMES: Record<keyof typeof KEYS, string> = {
  refresh: 'Refresh',
  dates: 'Change the dates',
  filters: 'Add a filter',
  insight: 'Add an insight',
  text: 'Add a text',
  undo: 'Undo a change of the layout',
  redo: 'Do it again',
}

export function KeysHelp() {
  return (
    <Popover label="Dashboard keyboard shortcuts" align="end" trigger={<IconButton label="Keyboard shortcuts" icon={<Keyboard size={16} aria-hidden />} />}>
      <div className="flex w-[min(20rem,calc(100vw-2rem))] flex-col gap-2 p-3">
        <h2 className="font-semibold">Dashboard keyboard shortcuts</h2>
        <dl className="flex flex-col gap-1.5">
          {(Object.keys(KEYS) as (keyof typeof KEYS)[]).map((name) => (
            <div key={name} className="flex items-center justify-between gap-3">
              <dt>{KEY_NAMES[name]}</dt>
              <dd className="flex gap-0.5">
                {showKeys(KEYS[name])
                  .flat()
                  .map((key) => (
                    <Kbd key={key}>{key}</Kbd>
                  ))}
              </dd>
            </div>
          ))}
        </dl>
      </div>
    </Popover>
  )
}
