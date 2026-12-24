import { ListFilter, RefreshCw } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { describeDateRange } from '@/lib/date-range'

import { type Change, chipsOf, ChipView, testsChip } from './chips'
import { countFilters, type Filters } from './filters'
import type { PanelTab } from './filter-panel'
import { isEdited, type Saved, useSavedFilters } from './saved-filters'

const SHOWN = 4

interface FilterBarProps {
  filters: Filters
  hidesTests: boolean
  /** How it is if nobody has chosen. */
  usualTests: boolean
  onChange: Change
  onReplace: (filters: Filters, savedId?: string) => void
  saved: Saved | undefined
  personName?: string | undefined
  /** Null while the player is shown. */
  panel: PanelTab | null
  onPanel: (tab: PanelTab | null) => void
  onSave: () => void
  onUpdate: () => void
  isLoading: boolean
  onReload: () => void
}

/** Above the list: which filters are on. Each can be changed or removed here. */
export function FilterBar(props: FilterBarProps) {
  const { filters, hidesTests, usualTests, onChange, onReplace, saved, personName, panel, onPanel, onSave, onUpdate, isLoading, onReload } = props
  const [showsAll, setShowsAll] = useState(false)
  const all = useSavedFilters()
  const chips = chipsOf(filters, { person: personName })
  if (hidesTests !== usualTests && hidesTests) chips.push(testsChip({ withoutTests: undefined }))
  const count = countFilters({ ...filters, withoutTests: undefined }) + (hidesTests === usualTests ? 0 : 1)
  const shown = showsAll ? chips : chips.slice(0, SHOWN)
  const edited = saved !== undefined && isEdited(saved, filters)
  const isOpen = panel !== null
  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center gap-1">
        <Button
          size="sm"
          variant={isOpen ? 'secondary' : 'ghost'}
          aria-expanded={isOpen}
          title={isOpen ? 'Hide filters' : 'Add a filter'}
          icon={<ListFilter size={14} aria-hidden />}
          onClick={() => onPanel(isOpen ? null : 'filters')}
        >
          Filters{count > 0 && ` (${count})`}
        </Button>
        <Menu
          trigger={
            <Button size="sm" variant="ghost">
              <span className="max-w-40 truncate">
                {saved ? `${saved.playlist.name || 'Without name'}${edited ? ' (edited)' : ''}` : 'All recordings'}
              </span>
            </Button>
          }
        >
          <MenuItem onSelect={() => onReplace({})}>All recordings</MenuItem>
          {(all.data?.length ?? 0) > 0 && <MenuSeparator />}
          {all.data?.map(({ playlist, search }) => (
            <MenuItem key={playlist.short_id} onSelect={() => onReplace(search, playlist.short_id)}>
              <span className="truncate">{playlist.name || 'Without name'}</span>
            </MenuItem>
          ))}
          <MenuSeparator />
          <MenuItem onSelect={onSave} disabled={count === 0 && filters.from === undefined}>
            Save current filters
          </MenuItem>
          <MenuItem onSelect={() => onPanel('saved')}>Manage saved filters</MenuItem>
        </Menu>
        <span className="flex-1" />
        <span className="truncate text-xs text-muted">{describeDateRange({ date_from: filters.from ?? '-3d', date_to: filters.to ?? null })}</span>
        <IconButton size="sm" label="Reload the list" loading={isLoading} icon={<RefreshCw size={14} aria-hidden />} onClick={onReload} />
      </div>
      {chips.length > 0 && (
        <div role="group" aria-label="Filters that are on" className="flex flex-wrap items-center gap-1">
          {chips.length > 1 && filters.match === 'any' && <span className="text-xs text-muted">Any of</span>}
          {shown.map((chip) => (
            <ChipView key={chip.key} chip={chip} onChange={onChange} />
          ))}
          {chips.length > SHOWN && (
            <Button size="sm" variant="ghost" onClick={() => setShowsAll(!showsAll)}>
              {showsAll ? 'Show less' : `+${chips.length - SHOWN} more`}
            </Button>
          )}
        </div>
      )}
      {saved && edited && (
        <div role="status" className="flex flex-wrap items-center gap-1 rounded-md bg-warning-soft px-2 py-1 text-xs">
          <span className="mr-auto">Saved filter changed.</span>
          <Button size="sm" onClick={onUpdate}>
            Update “{saved.playlist.name || 'filter'}”
          </Button>
          <Button size="sm" variant="ghost" onClick={onSave}>
            Save as copy
          </Button>
          <Button size="sm" variant="ghost" onClick={() => onReplace(saved.search, saved.playlist.short_id)}>
            Revert
          </Button>
        </div>
      )}
    </div>
  )
}
