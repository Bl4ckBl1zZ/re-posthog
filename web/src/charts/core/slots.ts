/**
 * How a series looks. A slot is its fixed number. There are eight colours, so
 * from the ninth on a dash or texture is added, and lines also have a marker.
 */
export const COLORS = 8

/** A theme can have more colours than the eight, up to this many. */
export const MOST_COLORS = 24

export const slotColor = (slot: number) => {
  const usual = `var(--chart-${(slot % COLORS) + 1})`
  return slot < COLORS ? usual : `var(--chart-${(slot % MOST_COLORS) + 1}, ${usual})`
}

/** The colour that somebody chose for a series, or that of its slot. */
export const colorOf = ({ slot, color }: { slot: number; color?: string | undefined }) => color ?? slotColor(slot)

/** Drawn around 0,0, about 9px wide. */
const MARKERS = [
  'M-4 0a4 4 0 1 0 8 0a4 4 0 1 0-8 0z',
  'M-3.5-3.5h7v7h-7z',
  'M0-4.8L4.8 3.5h-9.6z',
  'M0-5L5 0 0 5-5 0z',
  'M0 4.8L4.8-3.5h-9.6z',
  'M-1.5-4.5h3v3h3v3h-3v3h-3v-3h-3v-3h3z',
  'M0-4.8L4.6-1.5 2.8 3.9h-5.6L-4.6-1.5z',
  'M-2.5-4.6L0-2.1 2.5-4.6 4.6-2.5 2.1 0 4.6 2.5 2.5 4.6 0 2.1-2.5 4.6-4.6 2.5-2.1 0-4.6-2.5z',
]

export const slotMarker = (slot: number) => MARKERS[slot % COLORS]!

const DASHES: number[][] = [[], [12, 4], [12, 3, 3, 3], [6, 3], [12, 3, 3, 3, 3, 3]]

export const slotDash = (slot: number) => DASHES[Math.floor(slot / COLORS) % DASHES.length]!

/** Dots: the period is still in progress. */
export const INCOMPLETE_DASH = [2, 4]
/** Short dashes and half strength: the comparison period. */
export const PREVIOUS_DASH = [4, 3]
export const PREVIOUS_ALPHA = 0.5

/** Lines within an 8x8 tile. 0 is a plain fill. */
const TEXTURES = ['', 'M-2 6L6-2M2 10L10 2', 'M-2 2L6 10M2-2L10 6', 'M-2 6L6-2M2 10L10 2M-2 2L6 10M2-2L10 6', 'M4 0V8']

export function slotTexture(slot: number, all = false): string {
  const index = all ? slot : Math.floor(slot / COLORS)
  return TEXTURES[index % TEXTURES.length]!
}
