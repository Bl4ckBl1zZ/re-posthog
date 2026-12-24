import {
  INCOMPLETE_DASH,
  PREVIOUS_ALPHA,
  PREVIOUS_DASH,
  slotDash,
  slotMarker,
  slotTexture,
} from '../core/slots'
import type { Theme } from '../core/theme'
import type { BottomAxisLook, ValueTextLook } from '../types'
import { lead, slopesOf } from './curve'
import type { AxisNames, ChartSeries, Layout } from './layout'

const paint = (theme: Theme, { slot, color }: ChartSeries) => color ?? theme.series[slot % theme.series.length]!

export interface DrawInput {
  layout: Layout
  series: readonly ChartSeries[]
  count: number
  incompleteFrom: number
  highlight: string | null
  names?: AxisNames | undefined
  /** Writes the values at the points, for series that do not say so themselves. */
  showValues: boolean
  /** Curves instead of straight lines between the points. */
  smooth: boolean
  valueText: (series: number, index: number) => string
  bottomAxis?: BottomAxisLook | undefined
  /** Draws the line of the axis on the left. */
  leftBorder?: boolean | undefined
  valueLook?: ValueTextLook | undefined
}

const paths = new Map<string, Path2D>()

function path(data: string): Path2D {
  let made = paths.get(data)
  if (!made) paths.set(data, (made = new Path2D(data)))
  return made
}

export function drawSeries(
  canvas: HTMLCanvasElement,
  width: number,
  height: number,
  theme: Theme,
  input: DrawInput,
  scale = Math.max(1, devicePixelRatio),
) {
  const context = canvas.getContext('2d')
  if (!context) return
  canvas.width = Math.round(width * scale)
  canvas.height = Math.round(height * scale)
  context.scale(scale, scale)
  context.font = theme.font

  const { layout, series } = input
  drawGrid(context, theme, layout, input)
  drawAxes(context, theme, layout, height, input.names)
  context.save()
  context.beginPath()
  // A little room, so that lines and markers at the edges are not cut.
  context.rect(layout.left - 6, layout.top - 6, layout.right - layout.left + 12, layout.bottom - layout.top + 12)
  context.clip()
  if (layout.isBand) drawGoals(context, theme, layout, false)
  // Previous periods first, so they stay behind.
  for (const [previous, isBar] of [[true, true], [true, false], [false, true], [false, false]]) {
    series.forEach((one, s) => {
      // Lines are in front of bars.
      if (one.previous !== previous || (layout.kinds[s] === 'bar') !== isBar) return
      const dim = input.highlight !== null && input.highlight !== one.key ? 0.15 : 1
      context.globalAlpha = dim * (previous ? PREVIOUS_ALPHA : 1)
      if (isBar) drawBars(context, theme, input, s)
      else drawLine(context, theme, input, s)
    })
  }
  context.globalAlpha = 1
  drawOverlays(context, theme, input)
  context.restore()
  if (!layout.isBand) drawGoals(context, theme, layout, false)
  drawGoals(context, theme, layout, true)
  if (input.showValues || series.some(({ showValues }) => showValues)) drawValues(context, theme, input)
  context.textAlign = 'left'
  context.textBaseline = 'middle'
  context.fillStyle = theme.text
  layout.ends.forEach(({ text, y }) => context.fillText(text, layout.right + 8, y))
}

function drawGrid(context: CanvasRenderingContext2D, theme: Theme, layout: Layout, { bottomAxis = {}, leftBorder = false }: DrawInput) {
  const { left, right, top, bottom } = layout
  const hasBorder = bottomAxis.border !== false
  context.lineWidth = 1
  context.textAlign = 'right'
  context.textBaseline = 'middle'
  layout.y.ticks.forEach((tick, index) => {
    const y = Math.round(layout.y.at(tick)) + 0.5
    context.strokeStyle = tick === 0 && hasBorder ? theme.axis : theme.grid
    if (layout.grid || (tick === 0 && hasBorder)) {
      context.beginPath()
      context.moveTo(left, y)
      context.lineTo(right, y)
      context.stroke()
    }
    context.fillStyle = theme.muted
    context.fillText(layout.yLabels[index]!, left - 8, y)
  })
  if (leftBorder) {
    context.strokeStyle = theme.axis
    context.beginPath()
    context.moveTo(Math.round(left) + 0.5, top)
    context.lineTo(Math.round(left) + 0.5, bottom)
    context.stroke()
  }
  if (bottomAxis.labels === false) return
  if (bottomAxis.rotation) {
    // The end of the text is at its period, so that long ones go to the left and down.
    const turn = (-Math.abs(bottomAxis.rotation) * Math.PI) / 180
    context.textAlign = 'right'
    context.textBaseline = 'middle'
    for (const { index, label } of layout.xTicks) {
      context.save()
      context.translate(layout.x(index), bottom + 8)
      context.rotate(turn)
      context.fillText(label, 0, 0)
      context.restore()
    }
    return
  }
  context.textAlign = 'center'
  context.textBaseline = 'top'
  layout.xTicks.forEach(({ index, label }) => {
    const half = context.measureText(label).width / 2
    const x = Math.min(Math.max(layout.x(index), half), Math.max(half, right + 12 - half))
    context.fillText(label, x, bottom + 8)
  })
}

/** The axes on the right, and the names of the axes. */
function drawAxes(context: CanvasRenderingContext2D, theme: Theme, layout: Layout, height: number, names: AxisNames | undefined) {
  const { left, right, top, bottom } = layout
  context.textAlign = 'left'
  context.textBaseline = 'middle'
  const middle = (top + bottom) / 2
  const aside = (text: string, x: number, turn: 1 | -1) => {
    context.save()
    context.fillStyle = theme.muted
    context.textAlign = 'center'
    context.translate(x, middle)
    context.rotate((turn * Math.PI) / 2)
    context.fillText(text, 0, 0)
    context.restore()
  }
  for (const { y, labels, x, own, name } of layout.rightAxes) {
    // In the colour of its line, which says whose axis it is.
    context.fillStyle = own === null ? theme.muted : paint(theme, own)
    y.ticks.forEach((tick, index) => context.fillText(labels[index]!, x, y.at(tick)))
    if (name) aside(name.text, name.x, 1)
  }
  context.fillStyle = theme.muted
  context.textAlign = 'center'
  if (names?.x) context.fillText(names.x, (left + right) / 2, height - 8)
  if (layout.yName) aside(layout.yName, 8, -1)
}

/** One area for each run of periods without a gap. */
function fillBetween(context: CanvasRenderingContext2D, layout: Layout, from: Float64Array, to: Float64Array, count: number) {
  for (let start = 0; start < count; start++) {
    if (Number.isNaN(from[start]!)) continue
    let end = start
    while (end + 1 < count && !Number.isNaN(from[end + 1]!)) end++
    context.beginPath()
    for (let index = start; index <= end; index++) context.lineTo(layout.x(index), from[index]!)
    for (let index = end; index >= start; index--) context.lineTo(layout.x(index), to[index]!)
    context.fill()
    start = end
  }
}

function drawOverlays(context: CanvasRenderingContext2D, theme: Theme, { layout, series, highlight, count }: DrawInput) {
  context.save()
  for (const { series: s, kind, y, to } of layout.overlays) {
    const isDim = highlight !== null && highlight !== series[s]!.key
    if (to) {
      context.globalAlpha = isDim ? 0.04 : 0.16
      context.fillStyle = paint(theme, series[s]!)
      fillBetween(context, layout, y, to, count)
      continue
    }
    context.globalAlpha = isDim ? 0.15 : 0.8
    context.strokeStyle = paint(theme, series[s]!)
    context.lineWidth = 1.5
    context.setLineDash(kind === 'trend' ? [8, 4] : [])
    context.beginPath()
    trace(context, layout, y, 0, count)
    context.stroke()
  }
  context.restore()
}

/** Values at their points, as many as fit beside each other. */
function drawValues(context: CanvasRenderingContext2D, theme: Theme, input: DrawInput) {
  const { layout, series, count, valueText: text, showValues, valueLook = {} } = input
  const { position = 'end', background = false, size = 12 } = valueLook
  const turn = ((valueLook.rotation ?? 0) * Math.PI) / 180
  const taken: { x: number; y: number; half: number }[] = []
  context.save()
  context.textAlign = 'center'
  context.textBaseline = 'middle'
  context.lineWidth = 4
  context.lineJoin = 'round'
  context.strokeStyle = theme.surface
  if (size !== 12) context.font = context.font.replace('12px', `${size}px`)
  // The newest matter most, so they are the last to be left out.
  for (let index = count - 1; index >= 0; index--) {
    for (const s of series.keys()) {
      const to = layout.high[s]![index]!
      if (Number.isNaN(to) || series[s]!.previous || !(series[s]!.showValues ?? showValues)) continue
      const from = layout.low[s]![index]!
      const isBar = layout.kinds[s] === 'bar'
      const inside = isBar && layout.stacks[s]!
      // A part of a stack that is too thin has no room for its value.
      if (inside && Math.abs(to - from) < 14) continue
      const label = text(s, index)
      const wide = context.measureText(label).width
      // The room that it takes when it is turned.
      const half = (Math.abs(Math.cos(turn)) * wide + Math.abs(Math.sin(turn)) * size) / 2 + 2
      const tall = (Math.abs(Math.sin(turn)) * wide + Math.abs(Math.cos(turn)) * size) / 2
      const center = isBar ? layout.barX(s, index) + layout.barWidth / 2 : layout.x(index)
      const x = Math.min(Math.max(center, layout.left + half), Math.max(layout.left + half, layout.right + 12 - half))
      const isInMiddle = inside || (isBar && position === 'center' && Math.abs(to - from) >= 2 * tall)
      const y = isInMiddle ? (from + to) / 2 : to <= from ? to - tall - 5 : to + tall + 5
      if (taken.some((one) => Math.abs(one.x - x) < one.half + half && Math.abs(one.y - y) < 2 * tall + 1)) continue
      taken.push({ x, y, half })
      context.save()
      context.translate(x, y)
      context.rotate(turn)
      if (background) {
        context.fillStyle = valueLook.backgroundColor ?? paint(theme, series[s]!)
        context.beginPath()
        context.roundRect(-wide / 2 - 4, -size / 2 - 2, wide + 8, size + 4, 3)
        context.fill()
      } else context.strokeText(label, 0, 0)
      context.fillStyle = valueLook.color ?? (background ? theme.surface : theme.text)
      context.fillText(label, 0, 0)
      context.restore()
    }
  }
  context.restore()
}

function drawGoals(context: CanvasRenderingContext2D, theme: Theme, layout: Layout, names: boolean) {
  context.save()
  context.globalAlpha = 1
  for (const { y, label, color, hidesLabel, labelAt } of layout.goals) {
    if (names) {
      if (hidesLabel) continue
      const at = labelAt === 'start' ? layout.left + 4 : layout.right
      context.textAlign = labelAt === 'start' ? 'left' : 'right'
      const below = y - layout.top < 14
      context.textBaseline = below ? 'top' : 'bottom'
      context.lineWidth = 4
      context.lineJoin = 'round'
      context.strokeStyle = theme.surface
      context.strokeText(label, at, y + (below ? 4 : -3))
      context.fillStyle = theme.text
      context.fillText(label, at, y + (below ? 4 : -3))
    } else {
      context.strokeStyle = color ?? theme.muted
      context.lineWidth = 1.5
      context.setLineDash([6, 4])
      context.beginPath()
      context.moveTo(layout.left, y)
      context.lineTo(layout.right, y)
      context.stroke()
    }
  }
  context.restore()
}

/** Adds the points from `from` to `to`, with a break at each gap. */
function trace(context: CanvasRenderingContext2D, layout: Layout, values: Float64Array, from: number, to: number, slopes?: Float64Array) {
  const count = to - from
  const pixels = Math.max(1, layout.right - layout.left)
  let open = false
  if (count > pixels * 3) {
    // More points than pixels: the lowest and highest per column look the same.
    const size = count / Math.floor(pixels)
    for (let start = from; start < to; start += size) {
      let min = Infinity
      let max = -Infinity
      const end = Math.min(to, start + size)
      for (let index = Math.floor(start); index < end; index++) {
        const y = values[index]!
        if (y < min) min = y
        if (y > max) max = y
      }
      if (min > max) {
        open = false
        continue
      }
      const x = layout.x(Math.floor(start))
      if (open) context.lineTo(x, max)
      else context.moveTo(x, max)
      context.lineTo(x, min)
      open = true
    }
    return
  }
  for (let index = from; index < to; index++) {
    const y = values[index]!
    if (Number.isNaN(y)) {
      open = false
      continue
    }
    if (open) lead(context, values, layout.x, index - 1, index, slopes)
    else context.moveTo(layout.x(index), y)
    open = true
  }
}

function drawLine(context: CanvasRenderingContext2D, theme: Theme, input: DrawInput, s: number) {
  const { layout, series, count } = input
  const { slot, previous } = series[s]!
  const stacked = layout.stacks[s]!
  const high = layout.high[s]!
  const low = layout.low[s]!
  const slopesFor = (values: Float64Array) => (input.smooth ? slopesOf(values, layout.x) : undefined)
  const slopes = slopesFor(high)
  const color = paint(theme, series[s]!)
  const alpha = context.globalAlpha
  context.strokeStyle = color
  context.fillStyle = color
  context.lineJoin = 'round'
  context.lineCap = 'butt'
  context.lineWidth = previous ? 1.5 : series.length > 60 ? 1 : 2

  if (layout.kinds[s] === 'area') {
    context.globalAlpha = alpha * (stacked ? 0.35 : 0.12)
    const lowSlopes = slopesFor(low)
    let start = 0
    while (start < count) {
      if (Number.isNaN(high[start]!)) {
        start++
        continue
      }
      let end = start
      while (end < count && !Number.isNaN(high[end]!)) end++
      context.beginPath()
      trace(context, layout, high, start, end, slopes)
      context.lineTo(layout.x(end - 1), low[end - 1]!)
      for (let index = end - 2; index >= start; index--) lead(context, low, layout.x, index + 1, index, lowSlopes)
      context.fill()
      start = end
    }
    context.globalAlpha = alpha
  }

  // The previous period is over, so none of it is in progress.
  const solid = previous ? count : input.incompleteFrom
  context.setLineDash(previous ? PREVIOUS_DASH : slotDash(slot))
  context.beginPath()
  trace(context, layout, high, 0, solid, slopes)
  context.stroke()
  if (solid < count) {
    context.setLineDash(INCOMPLETE_DASH)
    context.beginPath()
    trace(context, layout, high, Math.max(0, solid - 1), count, slopes)
    context.stroke()
  }
  context.setLineDash([])

  // A value between two gaps has no line, so it needs a dot.
  const alone = (index: number) =>
    !Number.isNaN(high[index]!) && !(high[index - 1]! >= -Infinity) && !(high[index + 1]! >= -Infinity)
  const marked = !previous && !stacked && series.length <= 12
  const every = Math.max(1, Math.ceil(count / 8))
  const first = count <= 14 ? 0 : Math.floor(((slot % 8) / 8) * every)
  for (let index = 0; index < count; index++) {
    const isMarked = marked && (count <= 14 || index % every === first)
    if (Number.isNaN(high[index]!) || !(isMarked || alone(index))) continue
    context.save()
    context.translate(layout.x(index), high[index]!)
    const shape = path(slotMarker(slot))
    context.globalAlpha = Math.min(1, alpha * 2) * (alpha < 0.5 ? 0.15 : 1)
    context.strokeStyle = theme.surface
    context.lineWidth = 3
    context.stroke(shape)
    context.globalAlpha = alpha
    if (index >= input.incompleteFrom && !previous) {
      // Hollow, like the dotted line that leads to it.
      context.fillStyle = theme.surface
      context.fill(shape)
      context.strokeStyle = color
      context.lineWidth = 1.5
      context.stroke(shape)
    } else context.fill(shape)
    context.restore()
  }
}

function texture(context: CanvasRenderingContext2D, color: string, lines: string, surface: string): CanvasPattern | string {
  const tile = document.createElement('canvas')
  tile.width = tile.height = 8
  const tileContext = tile.getContext('2d')
  if (!tileContext) return color
  tileContext.fillStyle = color
  tileContext.fillRect(0, 0, 8, 8)
  tileContext.strokeStyle = surface
  tileContext.lineWidth = 1.5
  tileContext.stroke(path(lines))
  return context.createPattern(tile, 'repeat') ?? color
}

function drawBars(context: CanvasRenderingContext2D, theme: Theme, input: DrawInput, s: number) {
  const { layout, series, count } = input
  const { slot, previous, color: own } = series[s]!
  const stacked = layout.stacks[s]!
  const color = paint(theme, series[s]!)
  // On bars of a few pixels a texture is only noise.
  const lines = layout.barWidth >= 6 && own === undefined ? slotTexture(slot, theme.textures) : ''
  const fill = lines ? texture(context, color, lines, theme.surface) : color
  const alpha = context.globalAlpha
  const width = layout.barWidth
  const rounded = width >= 6
  const outermost = stacked ? stackEnds(input, s) : null
  context.fillStyle = fill
  context.strokeStyle = color
  for (let index = 0; index < count; index++) {
    const to = layout.high[s]![index]!
    const from = layout.low[s]![index]!
    if (Number.isNaN(to) || to === from) continue
    const up = to < from
    let size = Math.abs(from - to)
    // The gap between stacked bars, unless it would swallow the bar.
    const gap = stacked && from !== layout.bases[s] && size > 4 ? 2 : 0
    size = Math.max(size - gap, 1)
    const x = layout.barX(s, index)
    const y = up ? to : to - size
    const end = rounded && (!outermost || outermost[index]) ? Math.min(4, size, width / 2) : 0
    context.beginPath()
    if (end) context.roundRect(x, y, width, size, up ? [end, end, 0, 0] : [0, 0, end, end])
    else context.rect(x, y, width, size)
    if (index >= input.incompleteFrom && !previous) {
      context.globalAlpha = alpha * 0.3
      context.fill()
      context.globalAlpha = alpha
      if (width >= 4 && size >= 4) {
        context.save()
        context.clip()
        context.lineWidth = 3
        context.setLineDash([3, 3])
        context.stroke()
        context.restore()
      }
    } else context.fill()
  }
}

/** Only the outer end of a stack is rounded. */
function stackEnds({ layout, count }: DrawInput, s: number): boolean[] {
  return Array.from({ length: count }, (_, index) => {
    const own = layout.high[s]![index]!
    const up = own < layout.low[s]![index]!
    return !layout.high.some((high, other) => {
      const end = high[index]!
      if (layout.groups[other] !== layout.groups[s] || end === layout.low[other]![index]!) return false
      return up ? end < own - 0.01 : end > own + 0.01 && end > layout.bases[s]!
    })
  })
}
