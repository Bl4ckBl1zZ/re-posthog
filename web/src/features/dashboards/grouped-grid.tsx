import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, Copy, Ellipsis, FoldVertical, Palette, Pencil, Plus, Ungroup } from 'lucide-react'
import { type ReactNode, useRef, useState } from 'react'
import { GridTransferProvider } from 'react-grid-layout'

import { IconButton } from '@/components/button'
import { Menu, MenuChoice, MenuItem, MenuMore, MenuSeparator } from '@/components/menu'
import { Tabs } from '@/components/tabs'
import { cx } from '@/lib/cx'

import type { Customization, TileGroup } from './api'
import { TileGrid } from './grid'
import { type Band, groupOf, moveBand, showsTabs, stack } from './groups'
import type { Stand } from './history'
import { compactionOf, GAPS, type Placed, spacingOf } from './layout'
import { edgeOf, GROUP_COLORS } from './tile'

export type GroupAction = { do: 'rename' | 'dissolve' | 'copy' } | { do: 'change'; change: TileGroup }

interface GroupedGridProps {
  bands: readonly Band[]
  customization: Customization | undefined
  editing?: boolean
  onChange?: (places: Stand[]) => void
  /** Without it, groups have no menu. */
  onGroup?: ((key: string, action: GroupAction) => void) | undefined
  /** The entries of the menu that puts a new tile into a group. */
  addMenu?: ((group: string) => ReactNode) | undefined
  /** The group whose tab is open. Without it, the page keeps that to itself. */
  tab?: string | undefined
  onTab?: ((group: string) => void) | undefined
  children: (id: number) => ReactNode
}

/** The address has the key of a group, and this for the tiles without one. */
const OTHERS = 'none'
const tabOf = ({ group }: Band) => group ?? OTHERS

/** All tiles, with the groups as sections that open and close, or as tabs. */
export function GroupedGrid({ bands, customization, editing = false, onChange, onGroup, addMenu, tab, onTab, children }: GroupedGridProps) {
  /** Groups that somebody has opened or closed here. Others are as they are saved. */
  const [toggled, setToggled] = useState<Record<string, boolean>>({})
  const [ownTab, setOwnTab] = useState('')
  /** A tile that went to another group has been told about by both grids at once. */
  const wentOver = useRef(false)
  const isTabs = showsTabs(customization) && bands.some(({ group }) => group !== null)
  const canTransfer = editing && !isTabs && bands.length > 1

  const put = (key: string, places: Placed[]) => stack(bands.map((item) => (item.key === key ? { ...item, places } : item)))
  const grid = (band: Band) => (
    <div className={cx(band.places.length === 0 && 'dashboard-grid-empty relative rounded-lg border border-dashed border-line')}>
      {band.places.length === 0 && band.group !== null && (
        <div className="absolute inset-0 z-1 flex items-center justify-center gap-2 text-muted">
          <span>{canTransfer ? 'Drag tiles here, or' : 'No tiles yet.'}</span>
          {addMenu && (
            <Menu
              trigger={
                <button type="button" className="inline-flex items-center gap-1 rounded-sm text-accent hover:underline">
                  <Plus size={14} aria-hidden /> Add a tile
                </button>
              }
            >
              {addMenu(band.group)}
            </Menu>
          )}
        </div>
      )}
      <TileGrid
        places={band.places}
        editing={editing}
        gap={GAPS[spacingOf(customization)]}
        compaction={compactionOf(customization)}
        transfer={canTransfer ? band.key : undefined}
        onStart={() => (wentOver.current = false)}
        // Both answers to one drop come at the same time, in an order that nobody promises.
        onChange={(places) => queueMicrotask(() => !wentOver.current && onChange?.(put(band.key, places)))}
      >
        {children}
      </TileGrid>
    </div>
  )

  const menu = (band: Band) => {
    const { group } = band
    if (!onGroup || group === null) return null
    const { title, collapsed, color } = groupOf(customization, group)
    const at = bands.indexOf(band)
    const step = (by: -1 | 1) => onChange?.(stack(moveBand(bands, band.key, by)))
    const isEmpty = band.places.length === 0
    return (
      <Menu align="end" trigger={<IconButton size="sm" label={`Options of group ${title}`} icon={<Ellipsis size={14} aria-hidden />} />}>
        {addMenu && (
          <MenuMore label="Add tile" icon={<Plus size={14} aria-hidden />}>
            {addMenu(group)}
          </MenuMore>
        )}
        <MenuItem icon={<Pencil size={14} aria-hidden />} onSelect={() => onGroup(group, { do: 'rename' })}>
          Rename group
        </MenuItem>
        <MenuItem icon={<ArrowUp size={14} aria-hidden />} disabled={at <= 0 || isEmpty} onSelect={() => step(-1)}>
          {isTabs ? 'Move left' : 'Move up'}
        </MenuItem>
        <MenuItem icon={<ArrowDown size={14} aria-hidden />} disabled={at === bands.length - 1 || isEmpty} onSelect={() => step(1)}>
          {isTabs ? 'Move right' : 'Move down'}
        </MenuItem>
        <MenuItem icon={<Copy size={14} aria-hidden />} disabled={isEmpty} onSelect={() => onGroup(group, { do: 'copy' })}>
          Copy to another dashboard
        </MenuItem>
        <MenuItem icon={<FoldVertical size={14} aria-hidden />} onSelect={() => onGroup(group, { do: 'change', change: { collapsed: !collapsed } })}>
          {collapsed ? 'Show it open for everybody' : 'Show it closed for everybody'}
        </MenuItem>
        <MenuMore label="Colour" icon={<Palette size={14} aria-hidden />}>
          <MenuChoice
            label="Colour"
            value={GROUP_COLORS.some(({ value }) => value === color) ? (color ?? '') : ''}
            options={[{ value: '', label: 'No colour' }, ...GROUP_COLORS]}
            onChange={(next) => onGroup(group, { do: 'change', change: { color: next === '' ? null : next } })}
          />
        </MenuMore>
        <MenuSeparator />
        <MenuItem icon={<Ungroup size={14} aria-hidden />} onSelect={() => onGroup(group, { do: 'dissolve' })}>
          Dissolve group
        </MenuItem>
      </Menu>
    )
  }

  if (isTabs) {
    const wanted = onTab ? tab : ownTab
    const open = bands.find((band) => tabOf(band) === wanted) ?? bands[0]
    return (
      <Tabs
        label="Groups of tiles"
        value={open ? tabOf(open) : ''}
        onChange={(next) => (onTab ?? setOwnTab)(next)}
        tabs={bands.map((band) => ({
          value: tabOf(band),
          label: band.group === null ? 'Other tiles' : groupOf(customization, band.group).title,
          content:
            band !== open ? null : (
              <>
                {band.group !== null && onGroup && <div className="mb-2 flex justify-end">{menu(band)}</div>}
                {grid(band)}
              </>
            ),
        }))}
      />
    )
  }
  const sections = (
    <div className="flex flex-col gap-4">
      {bands.map((band) => {
        if (band.group === null) return <div key={band.key}>{grid(band)}</div>
        const { title, collapsed, color } = groupOf(customization, band.group)
        const isOpen = toggled[band.key] ?? !collapsed
        const Icon = isOpen ? ChevronDown : ChevronRight
        return (
          <section key={band.key} aria-label={title}>
            <div className={cx('mb-3 flex items-center gap-2 border-b border-line pb-1', edgeOf(color) !== '' && `border-l-4 pl-2 ${edgeOf(color)}`)}>
              <h2 className="min-w-0 flex-1 font-semibold">
                <button
                  type="button"
                  aria-expanded={isOpen}
                  className="flex max-w-full items-center gap-1.5 rounded-sm text-left"
                  onClick={() => setToggled((before) => ({ ...before, [band.key]: !isOpen }))}
                >
                  <Icon size={16} className="shrink-0" aria-hidden />
                  <span className="truncate">{title}</span>
                  {!isOpen && (
                    <span className="shrink-0 font-normal text-muted">
                      {band.places.length === 1 ? '1 tile' : `${band.places.length} tiles`}
                    </span>
                  )}
                </button>
              </h2>
              {menu(band)}
            </div>
            {isOpen && grid(band)}
          </section>
        )
      })}
    </div>
  )
  if (!canTransfer) return sections
  return (
    <GridTransferProvider
      // By the room that each grid has kept since the start of the drag. What is on top at the mouse is no answer: the
      // mark for the place in the old grid lies over the grids below it.
      pickTarget={(targets, x, y) =>
        targets.find(({ element }) => {
          const room = element?.parentElement?.getBoundingClientRect()
          return room !== undefined && x >= room.left && x <= room.right && y >= room.top && y <= room.bottom
        }) ?? null
      }
      onTransfer={({ item, fromGridId, toGridId, sourceLayout, targetLayout }) => {
        wentOver.current = true
        const read = (layout: typeof sourceLayout): Placed[] => layout.map(({ i, x, y, w, h }) => ({ id: Number(i), x, y, w, h }))
        const target = bands.find(({ key }) => key === toGridId)
        if (!target) return
        const next = bands.map((band) =>
          band.key === fromGridId ? { ...band, places: read(sourceLayout) } : band.key === toGridId ? { ...band, places: read(targetLayout) } : band,
        )
        const moved = Number(item.i)
        onChange?.(stack(next).map((place): Stand => (place.id === moved ? { ...place, group: target.group } : place)))
      }}
    >
      {sections}
    </GridTransferProvider>
  )
}
