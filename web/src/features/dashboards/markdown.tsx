import { ImageOff } from 'lucide-react'
import { type CSSProperties, type ReactNode, useState } from 'react'

import { Button } from '@/components/button'
import { cx } from '@/lib/cx'

import { type PictureTile, readPicture } from './picture'

/** Only addresses that cannot run anything. */
function safeUrl(url: string): string | undefined {
  return /^(https?:\/\/|mailto:)/i.test(url) ? url : undefined
}

const OWN = /^\/uploaded_media\/[0-9a-f-]{36}(?:$|[?#])/i

/** A picture that this server keeps, as a path. Those from PostHog have the address of the site in front. */
export function ownPicture(url: string): string | undefined {
  try {
    const { origin, pathname } = new URL(url, window.location.origin)
    return origin === window.location.origin && OWN.test(pathname) ? pathname : undefined
  } catch {
    return undefined
  }
}

interface PictureProps {
  src: string
  alt: string
  className?: string
  style?: CSSProperties
}

/** One from another server is only asked for after a click: that server learns who looks at it. */
export function Picture({ src, alt, className = 'max-w-full', style }: PictureProps) {
  const own = ownPicture(src)
  const [isWanted, setWanted] = useState(false)
  const [failed, setFailed] = useState(false)
  if (own === undefined && !/^https:\/\//i.test(src)) return alt
  if (failed) {
    return (
      <span className="inline-flex items-center gap-1 text-muted">
        <ImageOff size={14} aria-hidden /> {alt || 'This picture'} could not be loaded
      </span>
    )
  }
  if (own === undefined && !isWanted) {
    return (
      <Button size="sm" onClick={() => setWanted(true)}>
        Show picture from {new URL(src).host}
      </Button>
    )
  }
  return <img src={own ?? src} alt={alt} referrerPolicy="no-referrer" className={className} style={style} onError={() => setFailed(true)} />
}

/** A tile that is only a picture. */
export function PictureView({ picture: { src, alt, layout, x, y } }: { picture: PictureTile }) {
  return (
    <div className="flex h-full items-center justify-center">
      <Picture
        src={src}
        alt={alt}
        className={cx('h-full w-full', layout === 'cover' ? 'object-cover' : 'object-contain')}
        style={{ objectPosition: `${x}% ${y}%` }}
      />
    </div>
  )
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
    if (image !== undefined) parts.push(ownPicture(image) !== undefined || /^https:\/\//i.test(image) ? <Picture key={key} src={image} alt={alt ?? ''} /> : all)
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
  const picture = readPicture(text)
  if (picture) return <PictureView picture={picture} />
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
