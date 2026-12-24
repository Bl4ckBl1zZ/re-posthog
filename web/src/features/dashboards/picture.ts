/** A text tile that is only one picture, as PostHog stores it: an image of Markdown, or one element with its settings. */
export interface PictureTile {
  src: string
  alt: string
  /** `contain` shows all of it, `cover` fills the tile and cuts what does not fit. */
  layout: 'contain' | 'cover'
  /** Which part is shown, in percent from the left and from the top. */
  x: number
  y: number
}

const PLAIN = /^!\[([^\]]*)\]\(([^\s)]+)\)$/
const ELEMENT = /^<img\s[^<>]*>$/i

const percent = (value: string | null) => {
  const number = value === null || value.trim() === '' ? NaN : Number(value)
  return Number.isFinite(number) ? Math.min(100, Math.max(0, number)) : 50
}

/** Reads the settings only. The element itself is never put into the page. */
export function readPicture(body: string): PictureTile | null {
  const text = body.trim()
  const plain = PLAIN.exec(text)
  if (plain) return { src: plain[2]!, alt: plain[1]!, layout: 'contain', x: 50, y: 50 }
  if (!ELEMENT.test(text)) return null
  const image = new DOMParser().parseFromString(text, 'text/html').querySelector('img')
  const src = image?.getAttribute('src') ?? ''
  if (!image || src === '') return null
  return {
    src,
    alt: image.getAttribute('alt') ?? '',
    layout: image.getAttribute('data-layout') === 'cover' ? 'cover' : 'contain',
    x: percent(image.getAttribute('data-position-x')),
    y: percent(image.getAttribute('data-position-y')),
  }
}

const escape = (text: string) => text.replaceAll('&', '&amp;').replaceAll('"', '&quot;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')

export function writePicture({ src, alt, layout, x, y }: PictureTile): string {
  const isMoved = x !== 50 || y !== 50
  if (layout === 'contain' && !isMoved && !/[[\]]/.test(alt) && !/[\s)]/.test(src)) return `![${alt}](${src})`
  const settings = [
    `src="${escape(src)}"`,
    `alt="${escape(alt)}"`,
    ...(layout === 'cover' ? ['data-layout="cover"'] : []),
    ...(isMoved ? [`data-position-x="${x}"`, `data-position-y="${y}"`] : []),
  ]
  return `<img ${settings.join(' ')} />`
}
