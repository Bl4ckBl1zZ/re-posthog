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
const picture = (value: string) => (value.startsWith('data:') ? value : `data:image/png;base64,${value}`)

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
    case 'input': {
      if (box.inputType === 'button') return plain(string(box.value), `${FRAME};justify-content:center`)
      if (box.inputType === 'progress') return plain(`${string(box.value)} / ${string(box.max ?? 1)}`, GREY)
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
  const body = element(BODY, 'body', {}, boxes.map((box) => toNode(fieldsOf(box))))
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

/** The event as one of a web page. Others stay as they are. */
export function toDom(event: RawEvent): RawEvent {
  const data = fieldsOf(event.data)
  if (event.type === 2 && Array.isArray(data.wireframes)) {
    return { ...event, data: { node: toPage(data.wireframes), initialOffset: { top: 0, left: 0 } } }
  }
  if (event.type !== 3 || data.source !== 0) return event
  const lists = [data.adds, data.updates].map((list) => (Array.isArray(list) ? list.map(fieldsOf) : []))
  const [adds = [], updates = []] = lists
  if (![...adds, ...updates].some((item) => 'wireframe' in item)) return event
  const parentOf = (item: Fields) => (typeof item.parentId === 'number' ? item.parentId : BODY)
  const removes = Array.isArray(data.removes) ? (data.removes as unknown[]) : []
  return {
    ...event,
    data: {
      source: 0,
      texts: [],
      attributes: [],
      removes: [...removes, ...updates.map((item) => ({ parentId: parentOf(item), id: Number(fieldsOf(item.wireframe).id) }))],
      adds: [...adds, ...updates].flatMap((item) => flatten(parentOf(item), toNode(fieldsOf(item.wireframe)))),
    },
  }
}
