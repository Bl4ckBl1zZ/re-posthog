import type { Tick } from '../core/time'
import type { SeriesAxis } from './SeriesChart'

/** An axis of counted things, such as "Day 3". Shows every nth label that fits. */
export function plainAxis(name: string, labels: readonly string[], incompleteFrom = labels.length): SeriesAxis {
  return {
    count: labels.length,
    name,
    incompleteFrom,
    title: (index) => labels[index] ?? '–',
    ticks: (x, measure) => {
      const widest = Math.max(0, ...labels.map(measure)) + 14
      const room = labels.length > 1 ? x(1) - x(0) : Infinity
      const step = Math.max(1, Math.ceil(widest / room))
      const ticks: Tick[] = []
      for (let index = 0; index < labels.length; index += step) ticks.push({ index, label: labels[index]! })
      return ticks
    },
  }
}
