import { Ellipsis } from 'lucide-react'

import { IconButton } from '@/components/button'
import { Menu, MenuChoice, MenuItem, MenuSeparator } from '@/components/menu'

import type { Customization, Tile, TileBadge, TileChange } from './api'
import { groupOf } from './groups'
import { tileName } from './names'
import { nudge, type Placed } from './layout'
import { BADGES, TILE_COLORS } from './tile'
import { hasList } from './widgets'

export type TileMenuAction =
  | { do: 'edit' | 'move' | 'copy' | 'remove' | 'group' }
  | { do: 'change'; change: Omit<TileChange, 'id'> }
  | { do: 'place'; places: (before: readonly Placed[]) => Placed[] }

interface TileMenuProps {
  tile: Tile
  customization?: Customization | undefined
  /** Shows the steps for those who cannot drag. */
  arranging: boolean
  onAction: (action: TileMenuAction) => void
}

/** For the choice of no group. Keys of groups are never empty. */
const NO_GROUP = ''
const NEW_GROUP = ' new'
const NO_BADGE = ''

export function TileMenu({ tile, customization, arranging, onAction }: TileMenuProps) {
  const { insight, text, button_tile: button, widget } = tile
  const name = tileName(tile)
  const groups = Object.keys(customization?.groups ?? {})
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
          {button && <MenuItem onSelect={() => onAction({ do: 'edit' })}>Edit button</MenuItem>}
          {widget && hasList(widget.widget_type) && <MenuItem onSelect={() => onAction({ do: 'edit' })}>Edit settings</MenuItem>}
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
          <MenuChoice
            label="Group"
            value={tile.group_key ?? NO_GROUP}
            options={[
              { value: NO_GROUP, label: 'No group' },
              ...groups.map((key) => ({ value: key, label: groupOf(customization, key).title })),
              { value: NEW_GROUP, label: 'New group…' },
            ]}
            onChange={(key) =>
              onAction(key === NEW_GROUP ? { do: 'group' } : { do: 'change', change: { group_key: key === NO_GROUP ? null : key } })
            }
          />
          <MenuSeparator />
          <MenuItem onSelect={() => onAction({ do: 'move' })}>Move to another dashboard</MenuItem>
          <MenuItem onSelect={() => onAction({ do: 'copy' })}>Copy to another dashboard</MenuItem>
          <MenuSeparator />
          <MenuChoice
            label="Colour"
            value={TILE_COLORS.some(({ value }) => value === tile.color) ? (tile.color ?? 'white') : 'white'}
            options={TILE_COLORS.map(({ value, label }) => ({ value, label }))}
            onChange={(color) => onAction({ do: 'change', change: { color: color === 'white' ? null : color } })}
          />
          {(text ?? button) && (
            <MenuItem onSelect={() => onAction({ do: 'change', change: { transparent_background: tile.transparent_background !== true } })}>
              {tile.transparent_background ? 'Show a background' : 'Hide the background'}
            </MenuItem>
          )}
          <MenuChoice
            label="Badge"
            value={tile.badge ?? NO_BADGE}
            options={[{ value: NO_BADGE, label: 'None' }, ...Object.entries(BADGES).map(([value, label]) => ({ value, label }))]}
            onChange={(badge) => onAction({ do: 'change', change: { badge: badge === NO_BADGE ? null : (badge as TileBadge) } })}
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
