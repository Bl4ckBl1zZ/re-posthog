export const HEAT_STEPS = 6
const COLD_STEPS = 3

export interface Heat {
  background: string
  color: string
}

/** Colour for an amount between `min` and `max`. Below zero is red, zero has none. */
export function heat(value: number | null, min: number, max: number): Heat | undefined {
  if (value === null || !Number.isFinite(value) || value === 0) return undefined
  if (value < 0) {
    const step = Math.min(COLD_STEPS, Math.max(1, Math.ceil((value / Math.min(min, value)) * COLD_STEPS)))
    return { background: `var(--chart-cold-${step})`, color: `var(--chart-cold-ink-${step})` }
  }
  // Starts at 0 unless all values are high, where that would hide every difference.
  const low = min > max / 2 && max > min ? min : 0
  const step = Math.min(HEAT_STEPS, Math.max(1, Math.ceil(((value - low) / (max - low || 1)) * HEAT_STEPS)))
  return { background: `var(--chart-heat-${step})`, color: `var(--chart-heat-ink-${step})` }
}

/** Upper bounds of up to six groups with about as many values each. */
export function quantileBounds(values: readonly number[], steps = HEAT_STEPS): number[] {
  const sorted = values.filter((value) => value > 0).sort((a, b) => a - b)
  if (!sorted.length) return []
  const bounds = Array.from({ length: steps }, (_, i) => sorted[Math.ceil(((i + 1) / steps) * sorted.length) - 1]!)
  return [...new Set(bounds)]
}
