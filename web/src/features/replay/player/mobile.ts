import { type Fields, fieldsOf, type RawEvent } from './events'

/**
 * Mobile SDKs send screens as boxes ("wireframes") or pictures of them. This makes the page out of
 * them that rrweb plays. Controls are drawn as plain boxes with their text.
 */
interface Node {
  type: 0 | 1 | 2 | 3
  id: number
  [key: string]: unknown
}

/** The same ids as in PostHog: SDKs hang new boxes on 5. */
const DOCUMENT = 1
const DOCTYPE = 2
const HTML = 3
const HEAD = 4
const BODY = 5
/** What lies over the app. SDKs do not know these, so they are always there. */
const BARS = 7
const KEYBOARD_PLACE = 9
const KEYBOARD = 10

/** For what is inside of a box. The ids of SDKs are smaller. */
let nextId = 2 ** 40

const text = (content: string): Node => ({ type: 3, id: nextId++, textContent: content })
const element = (id: number, tagName: string, attributes: Fields, childNodes: Node[] = []): Node => ({
  type: 2,
  id,
  tagName,
  attributes,
  childNodes,
})

const pixels = (value: unknown) => (typeof value === 'number' ? `${value}px` : typeof value === 'string' ? value : undefined)
const string = (value: unknown) => (typeof value === 'string' || typeof value === 'number' ? String(value) : '')
/** Some SDKs send base64 in lines, or without its type, which browsers find out themselves. */
const picture = (value: string) => {
  const line = value.replaceAll(/\s/g, '')
  return line.startsWith('data:image/') ? line : `data:image/png;base64,${line}`
}

const ALIGN: Record<string, string> = { left: 'flex-start', top: 'flex-start', center: 'center', right: 'flex-end', bottom: 'flex-end' }

function styleOf(box: Fields): string {
  const style = fieldsOf(box.style)
  const rules: Record<string, string | undefined> = {
    position: 'fixed',
    left: pixels(box.x ?? 0),
    top: pixels(box.y ?? 0),
    width: pixels(box.width),
    height: pixels(box.height),
    'box-sizing': 'border-box',
    overflow: 'hidden',
    display: 'flex',
    'align-items': ALIGN[string(style.verticalAlign)],
    'justify-content': ALIGN[string(style.horizontalAlign)],
    color: string(style.color) || undefined,
    'background-color': string(style.backgroundColor) || undefined,
    'font-size': pixels(style.fontSize),
    'font-family': string(style.fontFamily) || undefined,
    'border-radius': pixels(style.borderRadius),
    'border-width': pixels(style.borderWidth),
    'border-style': style.borderWidth === undefined ? undefined : 'solid',
    'border-color': string(style.borderColor) || undefined,
    'padding-left': pixels(style.paddingLeft),
    'padding-right': pixels(style.paddingRight),
    'padding-top': pixels(style.paddingTop),
    'padding-bottom': pixels(style.paddingBottom),
  }
  if (typeof style.backgroundImage === 'string') {
    rules['background-image'] = `url("${picture(style.backgroundImage).replaceAll('"', '')}")`
    rules['background-size'] = string(style.backgroundSize) || 'auto'
    rules['background-repeat'] = 'no-repeat'
  }
  return Object.entries(rules)
    // A value ends at a semicolon, except in the picture above.
    .flatMap(([name, value]) => (value === undefined || (name !== 'background-image' && /[;{}]/.test(value)) ? [] : `${name}:${value}`))
    .join(';')
}

const FRAME = 'border:1px solid #9a9aa5;background:#fff;color:#222;padding:0 6px;align-items:center'
const GREY = 'background:#e4e4e9;color:#444;align-items:center;justify-content:center;font:12px sans-serif'

function toNode(box: Fields): Node {
  const id = Number(box.id)
  const style = styleOf(box)
  const children = Array.isArray(box.childWireframes) ? box.childWireframes.map((child) => toNode(fieldsOf(child))) : []
  const plain = (content: string, extra = '') =>
    element(id, 'div', { style: `${extra === '' ? '' : `${extra};`}${style}` }, [...(content === '' ? [] : [text(content)]), ...children])
  switch (box.type) {
    case 'text':
      return plain(string(box.text), 'white-space:pre-wrap')
    case 'image':
    case 'screenshot':
      if (typeof box.base64 !== 'string' || box.base64 === '') return plain('Image', GREY)
      return element(id, 'div', { style }, [
        element(nextId++, 'img', { src: picture(box.base64), style: 'width:100%;height:100%' }),
        ...children,
      ])
    case 'web_view':
      return plain(`Web page ${string(box.url)}`, GREY)
    case 'placeholder':
      return plain(string(box.label) || 'Hidden', GREY)
    case 'status_bar':
      return plain('', 'z-index:1')
    case 'navigation_bar':
      return plain(children.length === 0 ? '◀  ●  ■' : '', 'z-index:1;align-items:center;justify-content:center;gap:15%;color:#888;white-space:pre')
    case 'input': {
      if (box.inputType === 'button') return plain(string(box.value), `${FRAME};justify-content:center`)
      if (box.inputType === 'progress') {
        const [value, max] = [Number(box.value), Number(box.max ?? 1)]
        if (box.value == null || !(max > 0)) return plain('…', GREY)
        if (fieldsOf(box.style).bar === 'rating') return plain(`★ ${value} / ${max}`, 'align-items:center')
        const part = Math.min(100, Math.max(0, (value / max) * 100)) || 0
        return plain('', `border:1px solid #9a9aa5;background:linear-gradient(90deg,#8a8a94 ${part}%,#e4e4e9 ${part}%)`)
      }
      if (box.inputType === 'select') return plain(`${string(box.value)} ▾`, FRAME)
      const isChoice = ['checkbox', 'radio', 'toggle'].includes(string(box.inputType))
      if (isChoice) return plain(`${box.checked === true ? '☑' : '☐'} ${string(box.label)}`, 'align-items:center')
      return plain(string(box.value), FRAME)
    }
    default:
      return plain('')
  }
}

function toPage(boxes: unknown[]): Node {
  const head = element(HEAD, 'head', {}, [
    element(nextId++, 'style', { type: 'text/css' }, [
      { ...text('html,body{margin:0;background:#fff;font-family:sans-serif}img{object-fit:fill;display:block}'), isStyle: true },
    ]),
  ])
  const body = element(BODY, 'body', {}, [
    ...boxes.map((box) => toNode(fieldsOf(box))),
    element(BARS, 'div', {}),
    element(KEYBOARD_PLACE, 'div', {}),
  ])
  return {
    type: 0,
    id: DOCUMENT,
    childNodes: [
      { type: 1, id: DOCTYPE, name: 'html', publicId: '', systemId: '' },
      element(HTML, 'html', {}, [head, body]),
    ],
  }
}

/** rrweb wants each new node by itself, parents first. */
function flatten(parentId: number, node: Node): { parentId: number; nextId: null; node: Node }[] {
  const children = Array.isArray(node.childNodes) ? (node.childNodes as Node[]) : []
  const own = node.type === 3 ? node : { ...node, childNodes: [] }
  return [{ parentId, nextId: null, node: own }, ...children.flatMap((child) => flatten(node.id, child))]
}

const mutation = (event: RawEvent, adds: object[], removes: unknown[]): RawEvent => ({
  type: 3,
  timestamp: event.timestamp,
  data: { source: 0, texts: [], attributes: [], adds, removes },
})

/** Android tells when the keyboard comes and goes, but not what it looks like. */
function keyboard(event: RawEvent, payload: Fields): RawEvent {
  const removes = [{ parentId: KEYBOARD_PLACE, id: KEYBOARD }]
  if (payload.open !== true) return mutation(event, [], removes)
  const { x, y, width, height } = payload
  const place =
    x === undefined && y === undefined ? 'left:0;bottom:0' : `left:${pixels(Number(x) || 0)};top:${pixels(Number(y) || 0)}`
  const size = `width:${typeof width === 'number' ? pixels(width) : '100vw'};height:${pixels(Number(height) || 0)}`
  const box = element(KEYBOARD, 'div', { style: `position:fixed;z-index:2;display:flex;${GREY};${place};${size}` }, [text('Keyboard')])
  return mutation(event, flatten(KEYBOARD_PLACE, box), removes)
}

/** The event as one of a web page. Others stay as they are. */
export function toDom(event: RawEvent): RawEvent {
  const data = fieldsOf(event.data)
  if (event.type === 5 && data.tag === 'keyboard') return keyboard(event, fieldsOf(data.payload))
  // Touches that hit nothing in particular. rrweb needs something, or it does not show them.
  if (event.type === 3 && data.id === 0) return { ...event, data: { ...data, id: BODY } }
  if (event.type === 2 && Array.isArray(data.wireframes)) {
    return { ...event, data: { node: toPage(data.wireframes), initialOffset: { top: 0, left: 0 } } }
  }
  if (event.type !== 3 || data.source !== 0) return event
  const lists = [data.adds, data.updates].map((list) => (Array.isArray(list) ? list.map(fieldsOf) : []))
  const [adds = [], updates = []] = lists
  const removes = (Array.isArray(data.removes) ? data.removes : []).map(fieldsOf)
  // Android does not tell where a box was, and rrweb removes nothing without that.
  const isLost = removes.some(({ parentId }) => typeof parentId !== 'number')
  if (!isLost && ![...adds, ...updates].some((item) => 'wireframe' in item)) return event
  // A picture of the whole screen always takes the place of the one before.
  const parentOf = ({ parentId, wireframe }: Fields) =>
    typeof parentId === 'number' && parentId > 0 && fieldsOf(wireframe).type !== 'screenshot' ? parentId : BODY
  // An update has the whole box, so boxes in a box that also changed are there twice. The last one counts.
  const nodes = new Map<number, ReturnType<typeof flatten>[number]>()
  for (const item of [...adds, ...updates]) {
    for (const add of flatten(parentOf(item), toNode(fieldsOf(item.wireframe)))) nodes.set(add.node.id, add)
  }
  return mutation(event, [...nodes.values()], [
    ...removes.map((item) => (typeof item.parentId === 'number' ? item : { ...item, parentId: BODY })),
    ...updates.map((item) => ({ parentId: parentOf(item), id: Number(fieldsOf(item.wireframe).id) })),
  ])
}
