import { useState } from 'react'
import type { Hidden } from '../core/hooks'
import { Swatch, type SwatchSpec } from './Swatch'

export interface LegendItem {
  key: string
  label: string
  swatch: SwatchSpec
}

const SHOWN = 12

export function Legend({
  items,
  hidden,
  onHighlight,
}: {
  items: LegendItem[]
  hidden: Hidden
  onHighlight?: (key: string | null) => void
}) {
  const [all, setAll] = useState(false)
  const shown = all ? items : items.slice(0, SHOWN)
  return (
    <ul
      className="chart-legend"
      aria-label="Series"
      style={all ? { maxHeight: 160, overflowY: 'auto' } : undefined}
      onPointerLeave={() => onHighlight?.(null)}
    >
      {shown.map(({ key, label, swatch }) => (
        <li key={key}>
          <button
            type="button"
            aria-pressed={!hidden.has(key)}
            title={`${label}\nClick to hide or show, Shift+click to show only this one`}
            onClick={(event) => (event.shiftKey ? hidden.only(key) : hidden.toggle(key))}
            onPointerEnter={() => onHighlight?.(key)}
            onFocus={() => onHighlight?.(key)}
            onBlur={() => onHighlight?.(null)}
          >
            <Swatch {...swatch} />
            <span className="chart-clip">{label}</span>
          </button>
        </li>
      ))}
      {items.length > SHOWN && (
        <li>
          <button type="button" aria-expanded={all} onClick={() => setAll(!all)}>
            {all ? 'Show fewer' : `Show all ${items.length}`}
          </button>
        </li>
      )}
    </ul>
  )
}
