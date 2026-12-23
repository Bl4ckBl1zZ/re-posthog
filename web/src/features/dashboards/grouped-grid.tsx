import { ChevronDown, ChevronRight, Ellipsis } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { IconButton } from '@/components/button'
import { Menu, MenuChoice, MenuItem, MenuSeparator } from '@/components/menu'
import { Tabs } from '@/components/tabs'
import { cx } from '@/lib/cx'

import type { Customization, TileGroup } from './api'
import { TileGrid } from './grid'
import { type Band, groupOf, showsTabs, stack } from './groups'
import type { Placed } from './layout'
import { edgeOf, GROUP_COLORS } from './tile'

export type GroupAction = { do: 'rename' | 'dissolve' } | { do: 'change'; change: TileGroup }

interface GroupedGridProps {
  bands: readonly Band[]
  customization: Customization | undefined
  editing?: boolean
  onChange?: (places: Placed[]) => void
  /** Without it, groups have no menu. */
  onGroup?: ((key: string, action: GroupAction) => void) | undefined
  children: (id: number) => ReactNode
}

/** All tiles, with the groups as sections that open and close, or as tabs. */
export function GroupedGrid({ bands, customization, editing = false, onChange, onGroup, children }: GroupedGridProps) {
  /** Groups that somebody has opened or closed here. Others are as they are saved. */
  const [toggled, setToggled] = useState<Record<string, boolean>>({})
  const [tab, setTab] = useState('')
  const grid = (band: Band) => (
    <TileGrid
      places={band.places}
      editing={editing}
      onChange={(places) => onChange?.(stack(bands.map((item) => (item === band ? { ...item, places } : item))))}
    >
      {children}
    </TileGrid>
  )
  const menu = (key: string) => {
    if (!onGroup) return null
    const { title, collapsed, color } = groupOf(customization, key)
    return (
      <Menu align="end" trigger={<IconButton size="sm" label={`Options of group ${title}`} icon={<Ellipsis size={14} aria-hidden />} />}>
        <MenuItem onSelect={() => onGroup(key, { do: 'rename' })}>Rename group</MenuItem>
        <MenuItem onSelect={() => onGroup(key, { do: 'change', change: { collapsed: !collapsed } })}>
          {collapsed ? 'Show it open for everybody' : 'Show it closed for everybody'}
        </MenuItem>
        <MenuSeparator />
        <MenuChoice
          label="Colour"
          value={GROUP_COLORS.some(({ value }) => value === color) ? (color ?? '') : ''}
          options={[{ value: '', label: 'No colour' }, ...GROUP_COLORS]}
          onChange={(next) => onGroup(key, { do: 'change', change: { color: next === '' ? null : next } })}
        />
        <MenuSeparator />
        <MenuItem onSelect={() => onGroup(key, { do: 'dissolve' })}>Dissolve group</MenuItem>
      </Menu>
    )
  }

  if (showsTabs(customization) && bands.some(({ group }) => group !== null)) {
    const open = bands.find(({ key }) => key === tab) ?? bands[0]
    return (
      <Tabs
        label="Groups of tiles"
        value={open?.key ?? ''}
        onChange={setTab}
        tabs={bands.map((band) => ({
          value: band.key,
          label: band.group === null ? 'Other tiles' : groupOf(customization, band.group).title,
          content:
            band !== open ? null : (
              <>
                {band.group !== null && onGroup && <div className="mb-2 flex justify-end">{menu(band.group)}</div>}
                {grid(band)}
              </>
            ),
        }))}
      />
    )
  }
  return (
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
              {menu(band.group)}
            </div>
            {isOpen && grid(band)}
          </section>
        )
      })}
    </div>
  )
}
