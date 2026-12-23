import { Ellipsis } from 'lucide-react'

import { IconButton } from '@/components/button'
import { Menu, MenuChoice, MenuItem, MenuSeparator } from '@/components/menu'

import type { Tile, TileChange } from './api'
import { insightName } from './names'
import { nudge, type Placed } from './layout'
import { TILE_COLORS } from './tile'

export type TileMenuAction =
  | { do: 'edit' | 'move' | 'copy' | 'remove' }
  | { do: 'change'; change: Omit<TileChange, 'id'> }
  | { do: 'place'; places: (before: readonly Placed[]) => Placed[] }

interface TileMenuProps {
  tile: Tile
  /** Shows the steps for those who cannot drag. */
  arranging: boolean
  onAction: (action: TileMenuAction) => void
}

export function TileMenu({ tile, arranging, onAction }: TileMenuProps) {
  const { insight, text } = tile
  const name = insight ? insightName(insight) : (text?.body.slice(0, 40) ?? 'text')
  const place = (label: string, change: (places: readonly Placed[], now: Placed) => Placed[]) => (
    <MenuItem
      onSelect={() =>
        onAction({
          do: 'place',
          places: (before) => {
            const now = before.find(({ id }) => id === tile.id)
            return now ? change(before, now) : [...before]
          },
        })
      }
    >
      {label}
    </MenuItem>
  )
  return (
    <Menu align="end" trigger={<IconButton size="sm" label={`Options of ${name}`} icon={<Ellipsis size={14} aria-hidden />} />}>
      {arranging ? (
        <>
          {place('Move earlier', (all) => nudge(all, tile.id, 'earlier'))}
          {place('Move later', (all) => nudge(all, tile.id, 'later'))}
          <MenuSeparator />
          {place('Wider', (all, { w }) => nudge(all, tile.id, { w: w + 1 }))}
          {place('Narrower', (all, { w }) => nudge(all, tile.id, { w: Math.max(2, w - 1) }))}
          {place('Taller', (all, { h }) => nudge(all, tile.id, { h: h + 1 }))}
          {place('Shorter', (all, { h }) => nudge(all, tile.id, { h: h - 1 }))}
        </>
      ) : (
        <>
          {text && <MenuItem onSelect={() => onAction({ do: 'edit' })}>Edit text</MenuItem>}
          {insight && (
            <>
              <MenuItem onSelect={() => onAction({ do: 'change', change: { show_description: !tile.show_description } })}>
                {tile.show_description ? 'Hide description' : 'Show description'}
              </MenuItem>
              <MenuItem
                onSelect={() => {
                  const { ignoreDashboardFilters, ...rest } = tile.filters_overrides ?? {}
                  const filters_overrides = ignoreDashboardFilters ? rest : { ...rest, ignoreDashboardFilters: true }
                  onAction({ do: 'change', change: { filters_overrides } })
                }}
              >
                {tile.filters_overrides?.ignoreDashboardFilters ? 'Use the dashboard’s filters' : 'Ignore the dashboard’s filters'}
              </MenuItem>
            </>
          )}
          <MenuItem onSelect={() => onAction({ do: 'move' })}>Move to another dashboard</MenuItem>
          <MenuItem onSelect={() => onAction({ do: 'copy' })}>Copy to another dashboard</MenuItem>
          <MenuSeparator />
          <MenuChoice
            label="Colour"
            value={TILE_COLORS.some(({ value }) => value === tile.color) ? (tile.color ?? 'white') : 'white'}
            options={TILE_COLORS.map(({ value, label }) => ({ value, label }))}
            onChange={(color) => onAction({ do: 'change', change: { color: color === 'white' ? null : color } })}
          />
          <MenuSeparator />
          <MenuItem danger onSelect={() => onAction({ do: 'remove' })}>
            Remove from dashboard
          </MenuItem>
        </>
      )}
    </Menu>
  )
}
