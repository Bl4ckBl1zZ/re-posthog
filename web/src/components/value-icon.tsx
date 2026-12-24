import { AppWindow, Earth, Gamepad2, HelpCircle, type LucideIcon, Monitor, Smartphone, Tablet, Terminal, Tv, Watch } from 'lucide-react'
import type { ReactNode } from 'react'

import { cx } from '@/lib/cx'

import { flagFile, type IconKind, iconKindOf, logoFile, logoOf } from './value-icons'

export { type IconKind, iconKindOf }

/** Dark ones, which need a light ground where the page is dark. */
const DARK = new Set(['instagram', 'tiktok', 'debian'])

/** What has no logo here still has a shape. */
const SHAPES: readonly (readonly [RegExp, LucideIcon])[] = [
  [/xbox|playstation|nintendo|console|wii/i, Gamepad2],
  [/\btv\b|tvos|webos|tizen|roku/i, Tv],
  [/watch|wearable/i, Watch],
  [/tablet|ipad/i, Tablet],
  [/mobile|phone|blackberry/i, Smartphone],
  [/desktop|laptop/i, Monitor],
]
const NEUTRAL: Record<IconKind, LucideIcon> = { browser: AppWindow, system: Terminal, device: HelpCircle, country: Earth, app: AppWindow }

const APPLE =
  'M213.803 167.03c.442 47.58 41.74 63.413 42.197 63.615c-.35 1.116-6.599 22.563-21.757 44.716c-13.104 19.153-26.705 38.235-48.13 38.63c-21.05.388-27.82-12.483-51.888-12.483c-24.061 0-31.582 12.088-51.51 12.871c-20.68.783-36.428-20.71-49.64-39.793c-27-39.033-47.633-110.3-19.928-158.406c13.763-23.89 38.36-39.017 65.056-39.405c20.307-.387 39.475 13.662 51.889 13.662c12.406 0 35.699-16.895 60.186-14.414c10.25.427 39.026 4.14 57.503 31.186c-1.49.923-34.335 20.044-33.978 59.822M174.24 50.199c10.98-13.29 18.369-31.79 16.353-50.199c-15.826.636-34.962 10.546-46.314 23.828c-10.173 11.763-19.082 30.589-16.678 48.633c17.64 1.365 35.66-8.964 46.64-22.262'

interface ValueIconProps {
  kind: IconKind
  /** As it is stored. Countries by their two letters or their English name. Null if nobody knows it. */
  value: unknown
  /** The name for the tooltip and for screen readers. Leave it out where the name stands beside it. */
  label?: string | undefined
  /** Width and height, in pixels. */
  size?: number
  className?: string | undefined
}

/** The flag of a country, or the logo of a browser, a system or an app. A neutral picture for what is not known. */
export function ValueIcon({ kind, value, label, size = 16, className }: ValueIconProps) {
  const picture = pictureOf(kind, typeof value === 'string' ? value : '', size)
  return (
    <span
      {...(label === undefined ? { 'aria-hidden': true } : { role: 'img', 'aria-label': label, title: label })}
      data-value-icon={kind}
      className={cx('inline-flex shrink-0 items-center justify-center align-[-0.2em]', className)}
      style={{ width: size, height: size }}
    >
      {picture}
    </span>
  )
}

function pictureOf(kind: IconKind, value: string, size: number): ReactNode {
  const shape = (Icon: LucideIcon) => <Icon size={Math.round(size * 0.875)} aria-hidden className="text-muted" />
  if (value === '') return shape(HelpCircle)
  const shared = { alt: '', loading: 'lazy', decoding: 'async', draggable: false } as const
  if (kind === 'country') {
    const flag = flagFile(value)
    // With a line around it, since many are white at the edge.
    return flag ? <img {...shared} src={flag} width={size} height={size * 0.75} className="rounded-[2px] outline-1 -outline-offset-1 outline-text/15" /> : shape(NEUTRAL.country)
  }
  if (kind !== 'device') {
    const logo = logoOf(kind, value)
    if (logo === 'apple') {
      return (
        <svg viewBox="0 0 256 315" width={size} height={size * 0.875} fill="currentColor" aria-hidden className="text-text">
          <path d={APPLE} />
        </svg>
      )
    }
    const file = logo === null ? undefined : logoFile(logo)
    if (logo !== null && file) return <img {...shared} src={file} width={size} height={size} className={cx('size-full object-contain', DARK.has(logo) && 'rounded-xs bg-white')} />
  }
  return shape(SHAPES.find(([pattern]) => pattern.test(value))?.[1] ?? NEUTRAL[kind])
}

interface WithIconProps {
  /** The property that the value is of. Without a picture for it there is only the text. */
  property?: string | null | undefined
  /** Instead of the property. */
  kind?: IconKind | null | undefined
  value: unknown
  children: ReactNode
}

/** A value as text, with its picture before it. It takes part in the line, so long texts wrap or are cut as before. */
export function WithIcon({ property, kind = iconKindOf(property), value, children }: WithIconProps) {
  if (!kind || typeof value !== 'string' || value === '' || value.startsWith('$$_posthog')) return children
  return (
    <>
      <ValueIcon kind={kind} value={value} className="mr-1.5" />
      {children}
    </>
  )
}
