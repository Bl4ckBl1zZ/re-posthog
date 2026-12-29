import { type Fields, fieldsOf } from './events'

/** What matters of CSS to know where a rule ends: escapes, comments, texts, addresses, brackets, and anything else. */
const TOKEN =
  /\\[\s\S]|\/\*[\s\S]*?(?:\*\/|$)|"[^"\\\n]*(?:\\[\s\S][^"\\\n]*)*(?:["\n]|\\?$)|'[^'\\\n]*(?:\\[\s\S][^'\\\n]*)*(?:['\n]|\\?$)|url\(\s*(?!["'\s])[^)\\]*(?:\\[\s\S][^)\\]*)*\)?|[{};]|[^\s{};"'\\/]+|\S/gi

/**
 * A browser reads all texts of a `<style>` as one stylesheet, and they can be cut anywhere: Safari starts a new one
 * every 65,536 characters. rrweb reads each alone, so a cut within `@media` would let the rules after it apply always.
 * So texts that do not end between two rules are put together in the first of them. The others stay, empty, since later
 * changes name them.
 */
export function joinTexts(texts: readonly string[]): string[] {
  const css = texts.join('')
  const joined = texts.map(() => '')
  let [index, start, end, from] = [0, 0, texts[0]?.length ?? 0, 0]
  /** All cuts up to `position`, which are between two rules or are not. */
  const cut = (position: number, isBetween: boolean) => {
    while (index < texts.length - 1 && end <= position) {
      if (isBetween) {
        joined[start] = css.slice(from, end)
        start = index + 1
        from = end
      }
      index += 1
      end += texts[index]!.length
    }
  }
  let depth = 0
  let isBetween = true
  for (const { 0: token, index: position } of css.matchAll(TOKEN)) {
    cut(position, isBetween)
    cut(position + token.length - 1, false)
    if (token.startsWith('/*')) continue
    if (token === '{') depth += 1
    else if (token === '}') depth = Math.max(0, depth - 1)
    isBetween = depth === 0 && (token === '}' || token === ';')
  }
  cut(css.length, isBetween)
  joined[start] = css.slice(from)
  return joined
}

const isText = (node: Fields) => node.type === 3 && typeof node.textContent === 'string'

function join(nodes: Fields[]) {
  if (nodes.length < 2) return
  const texts = joinTexts(nodes.map((node) => node.textContent as string))
  nodes.forEach((node, index) => (node.textContent = texts[index]))
}

const isStyle = (node: Fields) => typeof node.tagName === 'string' && node.tagName.toLowerCase() === 'style'

function joinWithin(value: unknown) {
  const node = fieldsOf(value)
  if (!Array.isArray(node.childNodes)) return
  if (isStyle(node)) join(node.childNodes.map(fieldsOf).filter(isText))
  else node.childNodes.forEach(joinWithin)
}

/** In a page, and in what is added to one: there the texts of a new `<style>` come on their own, each with the id of the next one. */
export function joinStyles(data: unknown) {
  const { node, adds } = fieldsOf(data)
  joinWithin(node)
  if (!Array.isArray(adds)) return
  const all = adds.map(fieldsOf)
  const texts = new Map<unknown, Fields[]>()
  for (const add of all) {
    const added = fieldsOf(add.node)
    joinWithin(added)
    if (isStyle(added)) texts.set(added.id, [])
  }
  if (texts.size === 0) return
  for (const add of all) if (isText(fieldsOf(add.node))) texts.get(add.parentId)?.push(add)
  for (const parts of texts.values()) {
    const before = new Map<unknown, Fields>(parts.map((add) => [add.nextId ?? null, add]))
    const nodes: Fields[] = []
    for (let add = before.get(null); add && nodes.length < parts.length; add = before.get(fieldsOf(add.node).id)) nodes.push(fieldsOf(add.node))
    // Otherwise their order is not known.
    if (nodes.length === parts.length) join(nodes.reverse())
  }
}
