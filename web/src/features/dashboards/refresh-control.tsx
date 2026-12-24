import { ChevronDown, RefreshCw, X } from 'lucide-react'

import { Button, IconButton } from '@/components/button'
import { Menu, MenuChoice } from '@/components/menu'
import { TimeAgo } from '@/components/time'
import { useStored } from '@/lib/stored'

import type { RefreshAll } from './insight-tile'

const OFF = 0
const MINUTES = [1, 5, 15, 30, 60]
const nameOf = (minutes: number) => (minutes === 60 ? 'Every hour' : minutes === 1 ? 'Every minute' : `Every ${minutes} minutes`)

const isMinutes = (value: unknown) => (typeof value === 'number' && (value === OFF || value >= 1) ? value : undefined)

/**
 * How often all dashboards are calculated again. This browser remembers it. A link can have its own time, for a screen
 * on a wall, and that one counts until somebody chooses another.
 */
export function useAutoRefresh(fromLink: number | undefined, onLink: () => void) {
  const [stored, setStored] = useStored('dashboard-refresh', isMinutes, OFF)
  const minutes = fromLink !== undefined && fromLink >= 1 ? fromLink : stored
  const choose = (next: number) => {
    setStored(next)
    if (fromLink !== undefined) onLink()
  }
  return { minutes, choose }
}

interface RefreshControlProps {
  refresh: RefreshAll
  minutes: number
  onMinutes: (minutes: number) => void
}

/** When the numbers are from, new ones now, and new ones by themselves. */
export function RefreshControl({ refresh: { refreshAll, cancel, isRefreshing, progress, lastRefresh }, minutes, onMinutes }: RefreshControlProps) {
  const options = [OFF, ...MINUTES, ...(minutes === OFF || MINUTES.includes(minutes) ? [] : [minutes])]
  return (
    <div className="flex items-center gap-2">
      <span className="text-xs text-muted">
        {isRefreshing ? (
          <span role="status">{progress ? `Refreshing ${progress.done} of ${progress.total}` : 'Refreshing…'}</span>
        ) : (
          lastRefresh && (
            <>
              Last refreshed <TimeAgo value={lastRefresh} />
            </>
          )
        )}
      </span>
      <div className="flex items-center gap-px">
        {isRefreshing ? (
          <Button icon={<X size={14} aria-hidden />} onClick={cancel}>
            Cancel
          </Button>
        ) : (
          <Button icon={<RefreshCw size={14} aria-hidden />} onClick={refreshAll}>
            Refresh
          </Button>
        )}
        <Menu
          align="end"
          trigger={
            minutes === OFF ? (
              <IconButton label="Auto refresh" icon={<ChevronDown size={14} aria-hidden />} />
            ) : (
              <Button aria-label={`Auto refresh: ${nameOf(minutes)}`} icon={<ChevronDown size={14} aria-hidden />}>
                {minutes === 60 ? '1 h' : `${minutes} min`}
              </Button>
            )
          }
        >
          <MenuChoice
            label="Auto refresh"
            value={String(minutes)}
            options={options.map((value) => ({ value: String(value), label: value === OFF ? 'Off' : nameOf(value) }))}
            onChange={(value) => onMinutes(Number(value))}
          />
        </Menu>
      </div>
    </div>
  )
}
