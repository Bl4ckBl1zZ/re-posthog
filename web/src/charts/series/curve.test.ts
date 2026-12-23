import { expect, test } from 'vitest'

import { lead, slopesOf } from './curve'

const x = (index: number) => index * 10

/** The heights that the curve takes between two points. */
function heights(y: Float64Array, from: number): number[] {
  const slopes = slopesOf(y, x)
  let points: number[] = []
  lead({ moveTo: () => undefined, lineTo: () => undefined, bezierCurveTo: (_1, a, _2, b, _3, c) => (points = [y[from]!, a, b, c]) }, y, x, from, from + 1, slopes)
  const [p, q, r, s] = points as [number, number, number, number]
  return Array.from({ length: 21 }, (_, step) => step / 20).map((t) => (1 - t) ** 3 * p + 3 * (1 - t) ** 2 * t * q + 3 * (1 - t) * t * t * r + t ** 3 * s)
}

test('a smooth line stays between the values beside it', () => {
  const y = Float64Array.of(0, 0, 100, 90, 5, 5, 80, 81)
  for (let index = 0; index + 1 < y.length; index++) {
    const low = Math.min(y[index]!, y[index + 1]!)
    const high = Math.max(y[index]!, y[index + 1]!)
    for (const height of heights(y, index)) {
      expect(height).toBeGreaterThanOrEqual(low - 1e-9)
      expect(height).toBeLessThanOrEqual(high + 1e-9)
    }
  }
})

test('a gap ends the curve, and a straight line stays straight', () => {
  const slopes = slopesOf(Float64Array.of(1, 2, NaN, 7, NaN, 4, 6, 8), x)
  expect([...slopes].every(Number.isFinite)).toBe(true)
  expect([...slopes.slice(5)].map((slope) => slope.toFixed(3))).toEqual(['0.200', '0.200', '0.200'])
  expect(slopes[3]).toBe(0)
})
