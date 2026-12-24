/** What is selected in a text. */
export interface Selected {
  text: string
  from: number
  to: number
}

/** Puts signs around what is selected, or takes them away if they are there. */
export function around({ text, from, to }: Selected, sign: string, usual: string): Selected {
  const chosen = text.slice(from, to)
  if (text.slice(from - sign.length, from) === sign && text.slice(to, to + sign.length) === sign && chosen !== '') {
    return { text: text.slice(0, from - sign.length) + chosen + text.slice(to + sign.length), from: from - sign.length, to: to - sign.length }
  }
  const inside = chosen === '' ? usual : chosen
  return { text: text.slice(0, from) + sign + inside + sign + text.slice(to), from: from + sign.length, to: from + sign.length + inside.length }
}

const MARK = /^(#{1,6}\s+|[-*+]\s+|\d+[.)]\s+)/

/** Starts each selected line with a mark in place of the one it has, or takes it away if all have it already. */
export function atStart({ text, from, to }: Selected, markOf: (index: number) => string): Selected {
  const start = text.lastIndexOf('\n', from - 1) + 1
  const next = text.indexOf('\n', to)
  const end = next === -1 ? text.length : next
  const lines = text.slice(start, end).split('\n')
  const have = lines.every((line, index) => line.startsWith(markOf(index)))
  const changed = lines.map((line, index) => (have ? '' : markOf(index)) + line.replace(MARK, '')).join('\n')
  return { text: text.slice(0, start) + changed + text.slice(end), from: start, to: start + changed.length }
}

/** What Enter does at the end of a line of a list: it goes on, or ends if the line has nothing but its mark. */
export function nextItem(line: string): { insert: string } | 'end' | null {
  const [, space = '', mark = '', gap = '', rest = ''] = /^(\s*)([-*+]|\d+[.)])(\s+)(.*)$/.exec(line) ?? []
  if (mark === '') return null
  if (rest.trim() === '') return 'end'
  const next = /^\d/.test(mark) ? `${parseInt(mark) + 1}${mark.slice(-1)}` : mark
  return { insert: `\n${space}${next}${gap}` }
}

export type InlineStyle = 'bold' | 'italic' | 'code' | 'link' | 'image'

/** A part of a text with a form. The signs that make it are only shown while somebody is at it. */
export interface Styled {
  from: number
  to: number
  style: InlineStyle
  signs: readonly (readonly [from: number, to: number])[]
}

export interface StyledLine {
  from: number
  to: number
  style: 'heading' | 'bullet' | 'number' | 'rule'
  /** Of a heading, from 1. */
  level: number
  sign: readonly [from: number, to: number]
}

/** The same as in the tile, see `markdown.tsx`. */
const INLINE = /(!\[[^\]]*\]\([^\s)]+\))|\[([^\]]+)\]\([^\s)]+\)|`([^`]+)`|\*\*(.+?)\*\*|\*([^*\s][^*]*)\*|(https?:\/\/[^\s<>)]+)/g

function inlineOf(text: string, offset: number): Styled[] {
  return [...text.matchAll(INLINE)].flatMap((match): Styled[] => {
    const [all, image, label, code, bold, italic] = match
    const from = offset + match.index
    const to = from + all.length
    const within = (style: InlineStyle, inside: string, before: number): Styled[] => [
      { from, to, style, signs: [[from, from + before], [from + before + inside.length, to]] },
      ...(style === 'code' ? [] : inlineOf(inside, from + before)),
    ]
    if (image !== undefined) return [{ from, to, style: 'image', signs: [] }]
    if (label !== undefined) return within('link', label, 1)
    if (code !== undefined) return within('code', code, 1)
    if (bold !== undefined) return within('bold', bold, 2)
    if (italic !== undefined) return within('italic', italic, 1)
    return [{ from, to, style: 'link', signs: [] }]
  })
}

/** What has a form in a text, with its places. */
export function formOf(text: string): { lines: StyledLine[]; parts: Styled[] } {
  const lines: StyledLine[] = []
  const parts: Styled[] = []
  let from = 0
  for (const line of text.split('\n')) {
    const to = from + line.length
    const heading = /^(#{1,6})\s+/.exec(line)
    const item = /^(\s*)([-*+]|\d+[.)])\s+/.exec(line)
    let start = 0
    if (heading) {
      lines.push({ from, to, style: 'heading', level: heading[1]!.length, sign: [from, from + heading[0].length] })
      start = heading[0].length
    } else if (/^\s*(---+|\*\*\*+)\s*$/.test(line)) {
      lines.push({ from, to, style: 'rule', level: 0, sign: [from, to] })
      start = line.length
    } else if (item) {
      const at = from + item[1]!.length
      lines.push({ from, to, style: /^\d/.test(item[2]!) ? 'number' : 'bullet', level: 0, sign: [at, at + item[2]!.length] })
      start = item[0].length
    }
    parts.push(...inlineOf(line.slice(start), from + start))
    from = to + 1
  }
  return { lines, parts }
}
