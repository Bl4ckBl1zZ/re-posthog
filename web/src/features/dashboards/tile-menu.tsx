import { useQuery } from '@tanstack/react-query'
import type { LinkProps } from '@tanstack/react-router'
import {
  Bell,
  Copy,
  CopyPlus,
  Download,
  Ellipsis,
  Eye,
  FolderInput,
  Image,
  Link as LinkIcon,
  MoveDiagonal2,
  Palette,
  Pencil,
  RefreshCw,
  Settings2,
  SlidersHorizontal,
  TextCursorInput,
  Trash2,
} from 'lucide-react'
import type { ReactNode } from 'react'

import { useTeamId } from '@/app/session'
import { IconButton } from '@/components/button'
import { Menu, MenuChoice, MenuItem, MenuLink, MenuMore, MenuSeparator } from '@/components/menu'

import { type Customization, dashboardsQuery, type DashboardSummary, type Tile, type TileBadge, type TileChange } from './api'
import { hasDisplayOptions } from './display-options'
import { groupOf } from './groups'
import { nudge, type Placed } from './layout'
import { tileName } from './names'
import { readPicture } from './picture'
import { BADGES, TILE_COLORS } from './tile'
import type { TileExport, TileTools } from './tile-tools'
import { hasList } from './widgets'

export type TileMenuAction =
  | { do: 'edit' | 'rename' | 'override' | 'duplicate' | 'alerts' | 'display' | 'link' | 'remove' | 'delete' | 'group' }
  | { do: 'pick'; keep: boolean }
  | { do: 'send'; to: Pick<DashboardSummary, 'id' | 'name'>; keep: boolean }
  | { do: 'export'; as: TileExport }
  | { do: 'change'; change: Omit<TileChange, 'id'> }
  | { do: 'place'; places: (before: readonly Placed[]) => Placed[] }

interface TileMenuProps {
  tile: Tile
  dashboardId: number
  customization?: Customization | undefined
  /** Search of the page of the insight, so that it shows the numbers of this tile. */
  search?: object | undefined
  tools?: TileTools | undefined
  onAction: (action: TileMenuAction) => void
}

/** For the choice of no group. Keys of groups are never empty. */
const NO_GROUP = ''
const NEW_GROUP = ' new'
const NO_BADGE = ''
/** More of them are found faster by typing. */
const MOST_DASHBOARDS = 15

export function TileMenu({ tile, dashboardId, customization, search, tools, onAction }: TileMenuProps) {
  const teamId = useTeamId()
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
  const canEdit = text !== null || button != null || (widget != null && hasList(widget.widget_type))
  // The page of the insight checks what it gets, as with any address.
  const page = (to: string) => ({ to, params: { teamId, shortId: insight?.short_id }, search: search ?? {} }) as unknown as LinkProps
  const picture = (
    <>
      <MenuItem icon={<Image size={14} aria-hidden />} onSelect={() => onAction({ do: 'export', as: 'copy png' })}>
        Copy as PNG
      </MenuItem>
      <MenuItem icon={<RefreshCw size={14} aria-hidden />} disabled={tools?.isRunning === true} onSelect={() => tools?.refresh()}>
        Refresh data
      </MenuItem>
    </>
  )
  return (
    <Menu align="end" trigger={<IconButton size="sm" label={`Options of ${name}`} icon={<Ellipsis size={14} aria-hidden />} />}>
      {insight && (
        <>
          <MenuLink icon={<Eye size={14} aria-hidden />} link={page('/project/$teamId/insights/$shortId')}>
            View
          </MenuLink>
          <MenuLink icon={<Pencil size={14} aria-hidden />} link={page('/project/$teamId/insights/$shortId/edit')}>
            Edit
          </MenuLink>
          <MenuItem icon={<LinkIcon size={14} aria-hidden />} onSelect={() => onAction({ do: 'link' })}>
            Copy link
          </MenuItem>
          <MenuItem icon={<TextCursorInput size={14} aria-hidden />} onSelect={() => onAction({ do: 'rename' })}>
            Rename
          </MenuItem>
          <MenuItem icon={<SlidersHorizontal size={14} aria-hidden />} onSelect={() => onAction({ do: 'override' })}>
            Set override
          </MenuItem>
        </>
      )}
      {canEdit && (
        <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => onAction({ do: 'edit' })}>
          {text ? (readPicture(text.body) ? 'Edit image' : 'Edit text') : button ? 'Edit button' : 'Edit settings'}
        </MenuItem>
      )}
      <MenuItem icon={<CopyPlus size={14} aria-hidden />} onSelect={() => onAction({ do: 'duplicate' })}>
        Duplicate
      </MenuItem>
      {insight && (
        <MenuItem icon={<Bell size={14} aria-hidden />} onSelect={() => onAction({ do: 'alerts' })}>
          Alerts
        </MenuItem>
      )}
      <MenuSeparator />
      {insight && hasDisplayOptions(insight.query) && (
        <MenuItem icon={<Settings2 size={14} aria-hidden />} onSelect={() => onAction({ do: 'display' })}>
          Display options
        </MenuItem>
      )}
      {(insight ?? widget) && (
        <MenuItem onSelect={() => onAction({ do: 'change', change: { show_description: !tile.show_description } })}>
          {tile.show_description ? 'Hide description' : 'Show description'}
        </MenuItem>
      )}
      <MenuMore label="Set colour" icon={<Palette size={14} aria-hidden />}>
        <MenuChoice
          label="Colour"
          value={TILE_COLORS.some(({ value }) => value === tile.color) ? (tile.color ?? 'white') : 'white'}
          options={TILE_COLORS.map(({ value, label }) => ({ value, label }))}
          onChange={(color) => onAction({ do: 'change', change: { color: color === 'white' ? null : color } })}
        />
      </MenuMore>
      <MenuMore label="Set badge">
        <MenuChoice
          label="Badge"
          value={tile.badge ?? NO_BADGE}
          options={[{ value: NO_BADGE, label: 'None' }, ...Object.entries(BADGES).map(([value, label]) => ({ value, label }))]}
          onChange={(badge) => onAction({ do: 'change', change: { badge: badge === NO_BADGE ? null : (badge as TileBadge) } })}
        />
      </MenuMore>
      {(text ?? button) && (
        <MenuItem onSelect={() => onAction({ do: 'change', change: { transparent_background: tile.transparent_background !== true } })}>
          {tile.transparent_background ? 'Show a background' : 'Hide the background'}
        </MenuItem>
      )}
      {/* The same as dragging, for those who use the keyboard. */}
      <MenuMore label="Size and place" icon={<MoveDiagonal2 size={14} aria-hidden />}>
        {place('Move earlier', (all) => nudge(all, tile.id, 'earlier'))}
        {place('Move later', (all) => nudge(all, tile.id, 'later'))}
        <MenuSeparator />
        {place('Wider', (all, { w }) => nudge(all, tile.id, { w: w + 1 }))}
        {place('Narrower', (all, { w }) => nudge(all, tile.id, { w: Math.max(2, w - 1) }))}
        {place('Taller', (all, { h }) => nudge(all, tile.id, { h: h + 1 }))}
        {place('Shorter', (all, { h }) => nudge(all, tile.id, { h: h - 1 }))}
      </MenuMore>
      <MenuSeparator />
      <MenuMore label="Move to" icon={<FolderInput size={14} aria-hidden />}>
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
        <Dashboards without={dashboardId} onPick={(to) => onAction(to ? { do: 'send', to, keep: false } : { do: 'pick', keep: false })} />
      </MenuMore>
      <MenuMore label="Copy to" icon={<Copy size={14} aria-hidden />}>
        <Dashboards without={dashboardId} onPick={(to) => onAction(to ? { do: 'send', to, keep: true } : { do: 'pick', keep: true })} />
      </MenuMore>
      <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => onAction({ do: 'remove' })}>
        Remove from dashboard
      </MenuItem>
      {insight && (
        <MenuItem danger onSelect={() => onAction({ do: 'delete' })}>
          Delete insight everywhere…
        </MenuItem>
      )}
      {insight && tools && (
        <>
          <MenuSeparator />
          <MenuMore label="Export" icon={<Download size={14} aria-hidden />}>
            <MenuItem onSelect={() => onAction({ do: 'export', as: 'png' })}>PNG</MenuItem>
            <MenuItem onSelect={() => onAction({ do: 'export', as: 'csv' })}>CSV</MenuItem>
            <MenuItem onSelect={() => onAction({ do: 'export', as: 'xlsx' })}>XLSX</MenuItem>
            <MenuSeparator />
            <MenuItem onSelect={() => onAction({ do: 'export', as: 'copy csv' })}>Copy CSV</MenuItem>
          </MenuMore>
          {picture}
        </>
      )}
    </Menu>
  )
}

/** Asks for them when the menu beside is open. Pinned ones stand first. */
function Dashboards({ without, onPick }: { without: number; onPick: (dashboard: DashboardSummary | null) => void }): ReactNode {
  const { data, error } = useQuery(dashboardsQuery(useTeamId()))
  if (error) return <p className="max-w-60 px-2 py-1.5 text-danger">{error.message}</p>
  if (!data) return <p className="px-2 py-1.5 text-muted">Loading…</p>
  const all = data.results.filter(({ id }) => id !== without).toSorted((a, b) => Number(b.pinned) - Number(a.pinned) || a.name.localeCompare(b.name))
  if (all.length === 0) return <p className="px-2 py-1.5 text-muted">There is no other dashboard.</p>
  return (
    <>
      {all.slice(0, MOST_DASHBOARDS).map((dashboard) => (
        <MenuItem key={dashboard.id} onSelect={() => onPick(dashboard)}>
          <span className="min-w-0 truncate">{dashboard.name || 'Untitled'}</span>
        </MenuItem>
      ))}
      {all.length > MOST_DASHBOARDS && (
        <>
          <MenuSeparator />
          <MenuItem onSelect={() => onPick(null)}>Another dashboard…</MenuItem>
        </>
      )}
    </>
  )
}
