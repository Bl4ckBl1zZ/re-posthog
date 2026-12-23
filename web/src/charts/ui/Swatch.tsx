import { colorOf, PREVIOUS_ALPHA, PREVIOUS_DASH, slotColor, slotDash, slotMarker, slotTexture } from '../core/slots'

export interface SwatchSpec {
  slot: number
  /** In place of that of the slot. */
  color?: string | undefined
  kind: 'line' | 'fill'
  previous?: boolean
}

export function Swatch({ slot, color: own, kind, previous }: SwatchSpec) {
  const color = colorOf({ slot, color: own })
  const opacity = previous ? PREVIOUS_ALPHA : 1
  if (kind === 'fill') {
    const texture = own === undefined && slotTexture(slot)
    return (
      <svg width="12" height="12" aria-hidden="true" opacity={opacity}>
        <rect width="12" height="12" rx="3" fill={color} />
        {texture && <path d={texture} transform="translate(2 2)" stroke="var(--color-surface)" strokeWidth="1.5" />}
      </svg>
    )
  }
  const dash = (previous ? PREVIOUS_DASH : slotDash(slot)).join(' ')
  return (
    <svg width="24" height="12" aria-hidden="true" opacity={opacity}>
      <path d="M0 6H24" stroke={color} strokeWidth="2" strokeDasharray={dash || undefined} />
      {!previous && <path d={slotMarker(slot)} transform="translate(12 6)" fill={color} />}
    </svg>
  )
}

export const textureId = (id: string, slot: number) => `${id}-texture-${slot}`

/** Fill for a slot in SVG. Slots with a texture need `Textures` in the same drawing. */
export const slotFill = (id: string, slot: number, color?: string) =>
  color ?? (slotTexture(slot) ? `url(#${textureId(id, slot)})` : slotColor(slot))

export function Textures({ id, slots }: { id: string; slots: number[] }) {
  return (
    <defs>
      {[...new Set(slots)].filter((slot) => slotTexture(slot)).map((slot) => (
        <pattern key={slot} id={textureId(id, slot)} width="8" height="8" patternUnits="userSpaceOnUse">
          <rect width="8" height="8" fill={slotColor(slot)} />
          <path d={slotTexture(slot)} stroke="var(--color-surface)" strokeWidth="1.5" fill="none" />
        </pattern>
      ))}
    </defs>
  )
}
