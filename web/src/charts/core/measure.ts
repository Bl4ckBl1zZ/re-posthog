const segmenter = new Intl.Segmenter()
let context: CanvasRenderingContext2D | null | undefined

/** Text width at 12px. Without canvas, as in unit tests, an estimate. */
export function textWidth(text: string, font = '12px system-ui, sans-serif'): number {
  if (context === undefined) context = document.createElement('canvas').getContext('2d')
  if (!context) return text.length * 6.5
  if (context.font !== font) context.font = font
  return context.measureText(text).width
}

/** Shortens text to a width. Paths keep both ends, since their start is often the same. */
export function truncate(text: string, width: number, measure: (text: string) => number, middle = false): string {
  if (measure(text) <= width) return text
  // Whole characters, because an emoji can be many code units. The middle of a huge text never shows.
  const short = text.length > 2000 ? text.slice(0, 1000) + text.slice(-1000) : text
  const letters = [...segmenter.segment(short)].map(({ segment }) => segment)
  const cut = (length: number) => {
    if (!middle) return `${letters.slice(0, length).join('').trimEnd()}…`
    const head = Math.ceil(length / 3)
    return `${letters.slice(0, head).join('')}…${letters.slice(letters.length - (length - head)).join('')}`
  }
  let low = 0
  let high = Math.min(letters.length, 200)
  while (low < high) {
    const length = Math.ceil((low + high) / 2)
    if (measure(cut(length)) <= width) low = length
    else high = length - 1
  }
  return low > 0 ? cut(low) : ''
}
