import type { ReactNode } from 'react'

/** Only addresses that cannot run anything. */
function safeUrl(url: string): string | undefined {
  return /^(https?:\/\/|mailto:)/i.test(url) ? url : undefined
}

const INLINE = /!\[([^\]]*)\]\(([^\s)]+)\)|\[([^\]]+)\]\(([^\s)]+)\)|`([^`]+)`|\*\*(.+?)\*\*|\*([^*\s][^*]*)\*|(https?:\/\/[^\s<>)]+)/g

function inline(text: string): ReactNode[] {
  const parts: ReactNode[] = []
  let last = 0
  for (const match of text.matchAll(INLINE)) {
    const [all, alt, image, label, link, code, bold, italic, bare] = match
    parts.push(text.slice(last, match.index))
    last = match.index + all.length
    const key = match.index
    const href = safeUrl(link ?? bare ?? '')
    const source = safeUrl(image ?? '')
    if (image !== undefined) parts.push(source ? <img key={key} src={source} alt={alt ?? ''} className="max-w-full" /> : all)
    else if (href !== undefined) {
      parts.push(
        <a key={key} href={href} target="_blank" rel="noopener noreferrer" className="text-accent underline">
          {label === undefined ? bare : inline(label)}
        </a>,
      )
    } else if (code !== undefined) parts.push(<code key={key} className="rounded-sm bg-sunken px-1 font-mono text-xs">{code}</code>)
    else if (bold !== undefined) parts.push(<strong key={key}>{inline(bold)}</strong>)
    else if (italic !== undefined) parts.push(<em key={key}>{inline(italic)}</em>)
    else parts.push(all)
  }
  parts.push(text.slice(last))
  return parts
}

const HEADINGS = ['text-xl', 'text-lg', 'text-base']

/** The part of Markdown that text tiles use. Makes elements, never HTML, so nothing in the text can run. */
export function Markdown({ text }: { text: string }) {
  const blocks: ReactNode[] = []
  let list: { ordered: boolean; items: string[] } | null = null
  let lines: string[] = []
  const flush = () => {
    if (list) {
      const Tag = list.ordered ? 'ol' : 'ul'
      blocks.push(
        <Tag key={blocks.length} className={list.ordered ? 'list-decimal pl-5' : 'list-disc pl-5'}>
          {list.items.map((item, index) => (
            <li key={index}>{inline(item)}</li>
          ))}
        </Tag>,
      )
    }
    if (lines.length > 0) {
      blocks.push(
        <p key={blocks.length} className="whitespace-pre-line">
          {inline(lines.join('\n'))}
        </p>,
      )
    }
    list = null
    lines = []
  }
  for (const line of text.split(/\r?\n/)) {
    const heading = /^(#{1,6})\s+(.*)$/.exec(line)
    const item = /^\s*(?:([-*+])|\d+[.)])\s+(.*)$/.exec(line)
    if (heading) {
      flush()
      const size = HEADINGS[(heading[1]?.length ?? 1) - 1] ?? 'text-sm'
      // The page has the first level, and each tile with a title the second.
      blocks.push(<h2 key={blocks.length} className={`${size} font-semibold`}>{inline(heading[2] ?? '')}</h2>)
    } else if (/^\s*(---+|\*\*\*+)\s*$/.test(line)) {
      flush()
      blocks.push(<hr key={blocks.length} className="border-line" />)
    } else if (item) {
      const ordered = item[1] === undefined
      if (lines.length > 0 || (list as { ordered: boolean } | null)?.ordered !== ordered) flush()
      list ??= { ordered, items: [] }
      list.items.push(item[2] ?? '')
    } else if (line.trim() === '') flush()
    else {
      if (list) flush()
      lines.push(line)
    }
  }
  flush()
  return <div className="flex flex-col gap-2 wrap-anywhere">{blocks}</div>
}
