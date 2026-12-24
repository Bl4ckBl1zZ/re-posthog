/** Draws a canvas again at another scale, because enlarging its pixels would blur it. */
export const repaint = new WeakMap<HTMLCanvasElement, (scale: number) => HTMLCanvasElement>()

/** Removes characters that XML does not allow. One in an event name would make the whole image invalid. */
export function xmlSafe(text: string): string {
  return text.replace(/[^\t\n\r\u{20}-\u{D7FF}\u{E000}-\u{FFFD}\u{10000}-\u{10FFFF}]/gu, '')
}

type Draw = (context: CanvasRenderingContext2D) => void | Promise<void>

const SVG_STYLES = [
  'fill',
  'fill-opacity',
  'stroke',
  'stroke-width',
  'stroke-dasharray',
  'stroke-linecap',
  'stroke-linejoin',
  'stroke-opacity',
  'opacity',
  'font-family',
  'font-size',
  'font-weight',
  'text-anchor',
  'dominant-baseline',
  'paint-order',
]

function svgImage(svg: SVGSVGElement, box: DOMRect): Draw {
  const copy = svg.cloneNode(true) as SVGSVGElement
  const from = [svg, ...svg.querySelectorAll('*')]
  const to = [copy, ...copy.querySelectorAll('*')]
  from.forEach((element, index) => {
    // CSS does not apply inside an image, so the result of it is copied.
    const style = getComputedStyle(element)
    to[index]!.setAttribute('style', SVG_STYLES.map((name) => `${name}:${style.getPropertyValue(name)}`).join(';'))
  })
  for (const element of copy.querySelectorAll('[data-no-export]')) element.remove()
  copy.setAttribute('xmlns', 'http://www.w3.org/2000/svg')
  copy.setAttribute('width', String(box.width))
  copy.setAttribute('height', String(box.height))
  const xml = xmlSafe(new XMLSerializer().serializeToString(copy))
  const source = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(xml)}`
  return async (context) => {
    const image = new Image()
    image.src = source
    await image.decode()
    context.drawImage(image, box.x, box.y, box.width, box.height)
  }
}

function box(element: Element, origin: DOMRect): DOMRect {
  const rect = element.getBoundingClientRect()
  return new DOMRect(rect.x - origin.x, rect.y - origin.y, rect.width, rect.height)
}

function collect(element: Element, origin: DOMRect, draws: Draw[], scale: number) {
  const style = getComputedStyle(element)
  const area = box(element, origin)
  if (style.display === 'none' || style.visibility === 'hidden' || element.hasAttribute('data-no-export')) return
  if (element.classList.contains('chart-hidden')) return
  draws.push((context) => {
    context.save()
    context.globalAlpha *= Number(style.opacity || 1)
  })
  const { backgroundColor, borderBottomColor, borderBottomWidth, borderBottomStyle } = style
  const radius = parseFloat(style.borderTopLeftRadius) || 0
  const line = borderBottomStyle === 'none' ? 0 : parseFloat(borderBottomWidth) || 0
  const framed = line > 0 && style.borderTopWidth === borderBottomWidth && style.borderLeftWidth === borderBottomWidth
  draws.push((context) => {
    context.fillStyle = backgroundColor
    context.beginPath()
    context.roundRect(area.x, area.y, area.width, area.height, radius)
    context.fill()
    if (framed) {
      context.strokeStyle = borderBottomColor
      context.lineWidth = line
      context.beginPath()
      context.roundRect(area.x + line / 2, area.y + line / 2, area.width - line, area.height - line, radius)
      context.stroke()
    } else if (line) {
      context.fillStyle = borderBottomColor
      context.fillRect(area.x, area.bottom - line, area.width, line)
    }
  })
  if (style.overflowX !== 'visible') {
    draws.push((context) => {
      context.beginPath()
      context.rect(area.x, area.y, area.width, area.height)
      context.clip()
    })
  }
  if (element instanceof HTMLCanvasElement) {
    const image = repaint.get(element)?.(scale) ?? element
    if (image.width) draws.push((context) => context.drawImage(image, area.x, area.y, area.width, area.height))
  } else if (element instanceof SVGSVGElement) {
    draws.push(svgImage(element, area))
  } else {
    for (const child of element.childNodes) {
      if (child instanceof Element) collect(child, origin, draws, scale)
      else if (child instanceof Text) text(child, style, origin, draws)
    }
  }
  draws.push((context) => context.restore())
}

/** Word by word, because the browser decides where lines break. */
function text(node: Text, style: CSSStyleDeclaration, origin: DOMRect, draws: Draw[]) {
  const font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`
  const { color, textDecorationLine } = style
  const range = document.createRange()
  for (const match of node.data.matchAll(/\S+/g)) {
    range.setStart(node, match.index)
    range.setEnd(node, match.index + match[0].length)
    const rect = range.getBoundingClientRect()
    if (!rect.width) continue
    const x = rect.x - origin.x
    const y = rect.y - origin.y
    draws.push((context) => {
      context.font = font
      context.fillStyle = color
      const size = context.measureText(match[0])
      const ascent = size.fontBoundingBoxAscent
      context.fillText(match[0], x, y + (rect.height - ascent - size.fontBoundingBoxDescent) / 2 + ascent)
      if (textDecorationLine.includes('line-through')) context.fillRect(x, y + rect.height / 2, rect.width, 1)
    })
  }
}

const PADDING = 16
const HEADING = 28

/** Makes room for what is scrolled out of view. Undone before the browser paints. */
function unfold(element: HTMLElement): () => void {
  const body = element.querySelector<HTMLElement>('.chart-body')
  if (!body) return () => undefined
  const before = [element.style.width, body.style.height, body.scrollLeft, body.scrollTop] as const
  const { scrollWidth, scrollHeight, clientWidth, clientHeight } = body
  if (scrollWidth > clientWidth) element.style.width = `${scrollWidth}px`
  if (scrollHeight > clientHeight) body.style.height = `${scrollHeight}px`
  return () => {
    ;[element.style.width, body.style.height, body.scrollLeft, body.scrollTop] = before
  }
}

/** Draws what the element shows, with the title above it. Nothing leaves the browser. */
export async function toPng(element: HTMLElement, title: string, scale = 2): Promise<Blob> {
  const restore = unfold(element)
  const origin = element.getBoundingClientRect()
  const style = getComputedStyle(element)
  const probe = element.appendChild(document.createElement('span'))
  probe.style.color = 'var(--color-surface)'
  const surface = getComputedStyle(probe).color
  probe.remove()
  // Collected in one go, so a change during the export cannot mix two states.
  const draws: Draw[] = []
  collect(element, origin, draws, scale)
  restore()
  const canvas = document.createElement('canvas')
  canvas.width = Math.ceil((origin.width + 2 * PADDING) * scale)
  canvas.height = Math.ceil((origin.height + 2 * PADDING + HEADING) * scale)
  const context = canvas.getContext('2d')
  if (!context) throw new Error('This browser cannot draw images')
  context.scale(scale, scale)
  context.fillStyle = surface
  context.fillRect(0, 0, canvas.width, canvas.height)
  context.fillStyle = style.color
  context.font = `600 15px ${style.fontFamily}`
  context.fillText(title, PADDING, PADDING + 14, origin.width)
  context.translate(PADDING, PADDING + HEADING)
  for (const draw of draws) await draw(context)
  return new Promise((resolve, reject) =>
    canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error('The image is too large'))), 'image/png'),
  )
}

export function download(blob: Blob, title: string, extension: string) {
  const name = title.replace(/[^\p{L}\p{N}]+/gu, '-').replace(/^-|-$/g, '').slice(0, 80) || 'chart'
  const link = document.createElement('a')
  link.href = URL.createObjectURL(blob)
  link.download = `${name}.${extension}`
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 10_000)
}
