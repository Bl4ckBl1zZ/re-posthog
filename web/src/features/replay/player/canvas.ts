import type { Replayer } from '@rrweb/replay'

import { type Fields, fieldsOf, type RawEvent, SOURCE, TYPE } from './events'

type ReplayPlugin = NonNullable<NonNullable<ConstructorParameters<typeof Replayer>[1]>['plugins']>[number]

const TYPES = /^image\/(webp|png|jpeg)$/

/**
 * The picture of a canvas after a change. posthog-js records each of them as a whole one: clear,
 * then draw this bitmap. No other command is run, since recordings come from anyone.
 */
export function canvasPicture(data: Fields): string | null {
  const commands = Array.isArray(data.commands) ? data.commands.map(fieldsOf) : [data]
  const draw = commands.findLast(({ property }) => property === 'drawImage')
  const first = (value: unknown): Fields => fieldsOf(Array.isArray(value) ? value[0] : undefined)
  const blob = first(first(draw?.args).args)
  const { base64 } = first(blob.data)
  if (typeof base64 !== 'string' || typeof blob.type !== 'string' || !TYPES.test(blob.type)) return null
  return `data:${blob.type};base64,${base64}`
}

const px = (value: unknown) => (typeof value === 'number' && value > 0 ? `${value}px` : '')

/**
 * Without scripts, browsers show what is inside of a canvas instead of the canvas. So the picture
 * goes in there, and the canvas stays where rrweb expects it.
 */
function show(canvas: HTMLElement, src: string, width: unknown, height: unknown) {
  const own = canvas.querySelector<HTMLImageElement>(':scope > img')
  if (own) {
    own.src = src
    return
  }
  // The size of a canvas comes from its attributes if no style gives one, but only with scripts. It is
  // measured while it is empty: a picture that is loaded already would give it its own size.
  const style = canvas.ownerDocument.defaultView?.getComputedStyle(canvas)
  if (style) {
    if (style.display === 'inline') canvas.style.display = 'inline-block'
    const sum = (...values: string[]) => values.reduce((total, value) => total + (parseFloat(value) || 0), 0)
    const isWide = canvas.clientWidth > sum(style.paddingLeft, style.paddingRight)
    const isHigh = canvas.clientHeight > sum(style.paddingTop, style.paddingBottom)
    if (!isWide) canvas.style.width = px(width)
    if (!isHigh) canvas.style.height = px(height)
  }
  const image = canvas.ownerDocument.createElement('img')
  image.src = src
  image.alt = ''
  image.style.cssText = 'display:block;width:100%;height:100%'
  canvas.append(image)
}

/** Shows canvases without letting the recorded page run scripts, which rrweb needs for it. */
export function canvasPlugin(): ReplayPlugin & { destroy: () => void } {
  /** The newest picture by the id of its canvas. Only that one matters after a jump. */
  const waiting = new Map<number, Fields>()
  let frame = 0
  return {
    onBuild: (node, { id, replayer }) => {
      if (node.nodeName !== 'CANVAS') return
      const meta = replayer.getMirror().getMeta(node as Node)
      const { rr_dataURL: src, width, height } = fieldsOf(fieldsOf(meta).attributes)
      if (typeof src !== 'string' || !/^data:image\/(webp|png|jpeg);base64,/.test(src) || waiting.has(id)) return
      // It is in the page only after this.
      queueMicrotask(() => show(node as HTMLElement, src, Number(width) || 300, Number(height) || 150))
    },
    handler: (event, _, { replayer }) => {
      const { type, data }: RawEvent = event
      const change = fieldsOf(data)
      if (type !== TYPE.Incremental || change.source !== SOURCE.Canvas) return
      waiting.set(Number(change.id), change)
      frame ||= requestAnimationFrame(() => {
        frame = 0
        for (const [id, latest] of waiting) {
          const canvas = replayer.getMirror().getNode(id)
          const src = canvasPicture(latest)
          if (canvas?.nodeName === 'CANVAS' && src) show(canvas as HTMLElement, src, latest.displayWidth, latest.displayHeight)
        }
        waiting.clear()
      })
    },
    destroy: () => cancelAnimationFrame(frame),
  }
}
