type X = (index: number) => number

/** What `CanvasRenderingContext2D` and `Path2D` have for lines. */
interface Pen {
  moveTo: (x: number, y: number) => void
  lineTo: (x: number, y: number) => void
  bezierCurveTo: (x1: number, y1: number, x2: number, y2: number, x: number, y: number) => void
}

/**
 * The slope at each point of a smooth line that never goes above or below its neighbouring values
 * (Fritsch and Carlson), so that it shows no peak that is not in the data. NaN is a gap.
 */
export function slopesOf(y: Float64Array, x: X): Float64Array {
  const slopes = new Float64Array(y.length)
  const between = (index: number) => (y[index + 1]! - y[index]!) / (x(index + 1) - x(index))
  for (let index = 0; index < y.length; index++) {
    const before = index > 0 ? between(index - 1) : NaN
    const after = index + 1 < y.length ? between(index) : NaN
    if (Number.isNaN(before) || Number.isNaN(after)) continue
    // Flat at a peak, else at most three times as steep as the flatter side.
    if (before * after > 0) slopes[index] = Math.sign(after) * Math.min(Math.abs(before + after) / 2, 3 * Math.min(Math.abs(before), Math.abs(after)))
  }
  // The ends of each run lead straight to their neighbour.
  for (let index = 0; index < y.length; index++) {
    if (Number.isNaN(y[index]!)) continue
    const isStart = index === 0 || Number.isNaN(y[index - 1]!)
    const isEnd = index + 1 === y.length || Number.isNaN(y[index + 1]!)
    if (isStart !== isEnd) {
      const other = isStart ? index + 1 : index - 1
      const straight = between(Math.min(index, other))
      const next = isStart ? index + 2 : index - 2
      const isPair = !(y[next]! >= -Infinity)
      const slope = isPair ? straight : (3 * straight - slopes[other]!) / 2
      slopes[index] = slope * straight > 0 ? slope : 0
    }
  }
  return slopes
}

/** Goes from one point to the next, along the curve if there are slopes. */
export function lead(pen: Pen, y: Float64Array, x: X, from: number, to: number, slopes?: Float64Array) {
  if (!slopes) return pen.lineTo(x(to), y[to]!)
  const third = (x(to) - x(from)) / 3
  pen.bezierCurveTo(x(from) + third, y[from]! + slopes[from]! * third, x(to) - third, y[to]! - slopes[to]! * third, x(to), y[to]!)
}
