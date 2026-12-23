import { slotColor } from '@/charts'
import { Button } from '@/components/button'
import { Menu, MenuItem } from '@/components/menu'

import { presetOf } from './looks'
import { useOwnColors } from './themes'

const COLOURS = ['Blue', 'Orange', 'Teal', 'Yellow', 'Pink', 'Green', 'Purple', 'Red']

function Swatch({ slot, color }: { slot: number; color?: string | undefined }) {
  return <span aria-hidden className="size-3.5 shrink-0 rounded-full" style={{ background: color ?? slotColor(slot) }} />
}

interface ColorMenuProps {
  /** Whose colour it is. */
  name: string
  slot: number
  /** A colour of one's own, in place of the slot. */
  color?: string | undefined
  /** What it is without a choice. */
  usual: number
  /** `preset-1` and so on. `undefined` takes the choice back. */
  onPick: (color: string | undefined) => void
}

/** Picks one of the colours that charts have here. */
export function ColorMenu({ name, slot, color, usual, onPick }: ColorMenuProps) {
  const own = useOwnColors()
  const names = own ? own.map((_, index) => `Colour ${index + 1}`) : COLOURS
  return (
    <Menu trigger={<Button size="sm" variant="ghost" aria-label={`Colour of ${name}`} icon={<Swatch slot={slot} color={color} />} />}>
      <MenuItem icon={<Swatch slot={usual} />} onSelect={() => onPick(undefined)}>
        Automatic
      </MenuItem>
      {names.map((colour, index) => (
        <MenuItem key={colour} icon={<Swatch slot={index} />} onSelect={() => onPick(presetOf(index, own !== undefined))}>
          {colour}
        </MenuItem>
      ))}
    </Menu>
  )
}
