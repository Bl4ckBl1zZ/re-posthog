import type { ValueFormat } from '../types'

export interface Scale {
  /** Position of a value; NaN when it cannot be shown, such as 0 on a log scale. */
  at: (value: number) => number
  ticks: number[]
  /** Where bars and areas start. */
  base: number
}

const DURATION_STEPS = [
  1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400, 172800, 604800, 1209600,
  2592000,
]

function niceStep(raw: number, unit: number): number {
  if (unit > 0) {
    const step = DURATION_STEPS.find((s) => s >= raw * unit)
    if (step && raw * unit >= 0.5) return step / unit
  }
  const power = 10 ** Math.floor(Math.log10(raw))
  const lead = raw / power
  return (lead <= 1 ? 1 : lead <= 2 ? 2 : lead <= 5 ? 5 : 10) * power
}

/** Round values that cover the range. Always at least two. */
export function linearTicks(min: number, max: number, count: number, format?: ValueFormat): number[] {
  if (!(max > min)) max = min + 1
  // Seconds per unit of the value, so that durations step by 15m and not by 1000s.
  const unit = format?.kind === 'duration' ? 1 : format?.kind === 'duration_ms' ? 0.001 : 0
  const step = niceStep(max / Math.max(1, count) - min / Math.max(1, count), unit)
  const first = Math.floor(min / step + 1e-9)
  const last = Math.ceil(max / step - 1e-9)
  const ticks: number[] = []
  // "+ 0" turns -0 into 0.
  for (let i = first; i <= last; i++) ticks.push(Number((i * step).toPrecision(12)) + 0)
  return ticks
}

export function linearScale(
  min: number,
  max: number,
  from: number,
  to: number,
  count: number,
  format?: ValueFormat,
): Scale {
  const ticks = linearTicks(min, max, count, format)
  const low = ticks[0]!
  const high = ticks[ticks.length - 1]!
  const at = (value: number) => from + ((value - low) / (high - low)) * (to - from)
  return { at, ticks, base: at(Math.min(Math.max(0, low), high)) }
}

/** `min` and `max` are the smallest and largest positive value. */
export function logScale(min: number, max: number, from: number, to: number, count: number): Scale {
  if (!(min > 0) || !(max > 0)) [min, max] = [1, 10]
  let low = Math.floor(Math.log10(min) + 1e-9)
  let high = Math.ceil(Math.log10(max) - 1e-9)
  if (low === high) {
    low -= 1
    high += 1
  }
  const every = Math.max(1, Math.ceil((high - low) / Math.max(1, count)))
  const ticks: number[] = []
  const steps = high - low <= 2 && count >= 4 ? [1, 2, 5] : [1]
  for (let power = low; power <= high; power += every) {
    for (const lead of steps) {
      if (power < high || lead === 1) ticks.push(Number((lead * 10 ** power).toPrecision(12)))
    }
  }
  const at = (value: number) => (value > 0 ? from + ((Math.log10(value) - low) / (high - low)) * (to - from) : NaN)
  return { at, ticks, base: from }
}
